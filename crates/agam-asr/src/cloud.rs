use std::sync::Arc;
use std::time::{Duration, Instant};

use agam_core::{AgamError, Result};
use async_trait::async_trait;
use futures::{SinkExt, StreamExt};
use reqwest::multipart::{Form, Part};
use serde::Deserialize;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;

use crate::{
    AsrCaps, AsrOptions, BackendId, SpeechEngine, StreamingSession, Transcript, TranscriptSegment,
};

/// Callback supplying a cloud API key from the OS keychain or environment.
/// Agam never hardcodes credentials in config or source files.
pub type ApiKeyProvider = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// OpenAI-compatible HTTP multipart transcription engine (`/v1/audio/transcriptions`).
/// Works with OpenAI, Groq, Together, and local Whisper HTTP servers.
pub struct OpenAiCompatCloudEngine {
    id: BackendId,
    base_url: String,
    model: String,
    api_key_provider: ApiKeyProvider,
    client: reqwest::Client,
}

impl OpenAiCompatCloudEngine {
    pub fn new(
        id: impl Into<BackendId>,
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key_provider: ApiKeyProvider,
    ) -> Result<Self> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| AgamError::Asr(format!("failed to build cloud ASR HTTP client: {e}")))?;
        Ok(Self {
            id: id.into(),
            base_url: base_url.into().trim_end_matches('/').to_string(),
            model: model.into(),
            api_key_provider,
            client,
        })
    }

    /// Endpoint URL for `/audio/transcriptions` (accepts either `.../v1` or host root).
    fn endpoint_url(&self) -> String {
        if self.base_url.ends_with("/audio/transcriptions") {
            self.base_url.clone()
        } else if self.base_url.ends_with("/v1") {
            format!("{}/audio/transcriptions", self.base_url)
        } else {
            format!("{}/v1/audio/transcriptions", self.base_url)
        }
    }
}

#[derive(Debug, Deserialize)]
struct OpenAiSegment {
    start: f64,
    end: f64,
    text: String,
}

#[derive(Debug, Deserialize)]
struct OpenAiTranscriptionResp {
    text: String,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    segments: Vec<OpenAiSegment>,
}

#[async_trait]
impl SpeechEngine for OpenAiCompatCloudEngine {
    fn id(&self) -> BackendId {
        self.id.clone()
    }

    fn capabilities(&self) -> AsrCaps {
        AsrCaps {
            streaming: false,
            local: false,
            gpu_accelerated: true,
            timestamps: true,
            supported_languages: vec!["mul".into()],
        }
    }

    async fn is_available(&self) -> bool {
        (self.api_key_provider)().is_some_and(|k| !k.trim().is_empty())
    }

    async fn transcribe(
        &self,
        samples: &[f32],
        sample_rate: u32,
        opts: &AsrOptions,
    ) -> Result<Transcript> {
        let api_key = (self.api_key_provider)()
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| {
                AgamError::PermissionDenied("cloud ASR API key not configured".into())
            })?;

        let wav_bytes = encode_pcm16_wav(samples, sample_rate);
        let file_part = Part::bytes(wav_bytes)
            .file_name("audio.wav")
            .mime_str("audio/wav")
            .map_err(|e| AgamError::Asr(format!("multipart mime error: {e}")))?;

        let mut form = Form::new()
            .part("file", file_part)
            .text("model", self.model.clone())
            .text(
                "response_format",
                if opts.enable_timestamps {
                    "verbose_json".to_string()
                } else {
                    "json".to_string()
                },
            );

        if let Some(lang) = &opts.language {
            form = form.text("language", lang.clone());
        }
        if let Some(prompt) = build_prompt(opts) {
            form = form.text("prompt", prompt);
        }

        let started = Instant::now();
        let resp = self
            .client
            .post(self.endpoint_url())
            .bearer_auth(api_key)
            .multipart(form)
            .send()
            .await
            .map_err(|e| AgamError::Asr(format!("cloud ASR request failed: {e}")))?;

        let status = resp.status();
        let body = resp
            .text()
            .await
            .map_err(|e| AgamError::Asr(format!("cloud ASR body read failed: {e}")))?;

        if !status.is_success() {
            return Err(AgamError::Asr(format!("cloud ASR HTTP {status}: {body}")));
        }

        let parsed: OpenAiTranscriptionResp = serde_json::from_str(&body)?;
        let latency_ms = started.elapsed().as_millis() as u64;
        let duration_ms = if sample_rate > 0 {
            (samples.len() as u64 * 1000) / sample_rate as u64
        } else {
            0
        };
        let segments = parsed
            .segments
            .into_iter()
            .map(|s| TranscriptSegment {
                start_ms: (s.start * 1000.0).max(0.0) as u64,
                end_ms: (s.end * 1000.0).max(0.0) as u64,
                text: s.text,
                confidence: None,
            })
            .collect();

        Ok(Transcript {
            text: parsed.text,
            language: parsed.language.or_else(|| opts.language.clone()),
            duration_ms,
            latency_ms,
            engine: self.id.clone(),
            segments,
        })
    }

    async fn start_stream(
        &self,
        _opts: &AsrOptions,
        _partial_tx: mpsc::Sender<String>,
    ) -> Result<Box<dyn StreamingSession>> {
        Err(AgamError::NotSupported(
            "OpenAI-compatible /v1/audio/transcriptions is batch-only; use DeepgramStreamEngine for streaming"
                .into(),
        ))
    }
}

/// Deepgram streaming WebSocket ASR client (`/v1/listen`).
pub struct DeepgramStreamEngine {
    id: BackendId,
    ws_base_url: String,
    model: String,
    api_key_provider: ApiKeyProvider,
}

impl DeepgramStreamEngine {
    pub fn new(
        id: impl Into<BackendId>,
        ws_base_url: impl Into<String>,
        model: impl Into<String>,
        api_key_provider: ApiKeyProvider,
    ) -> Self {
        Self {
            id: id.into(),
            ws_base_url: ws_base_url.into().trim_end_matches('/').to_string(),
            model: model.into(),
            api_key_provider,
        }
    }

    fn build_ws_url(&self, opts: &AsrOptions, sample_rate: u32) -> Result<String> {
        let base = if self.ws_base_url.ends_with("/listen") {
            self.ws_base_url.clone()
        } else {
            format!("{}/v1/listen", self.ws_base_url)
        };
        let mut parsed = url::Url::parse(&base)
            .map_err(|e| AgamError::Asr(format!("invalid deepgram ws url '{base}': {e}")))?;
        {
            let mut q = parsed.query_pairs_mut();
            q.append_pair("model", &self.model);
            q.append_pair("encoding", "linear16");
            q.append_pair("sample_rate", &sample_rate.to_string());
            q.append_pair("channels", "1");
            q.append_pair("interim_results", "true");
            if let Some(lang) = &opts.language {
                q.append_pair("language", lang);
            }
            for kw in &opts.hotwords {
                q.append_pair("keywords", kw);
            }
        }
        Ok(parsed.to_string())
    }
}

#[derive(Debug, Deserialize)]
struct DeepgramMessage {
    #[serde(default)]
    is_final: bool,
    #[serde(default)]
    channel: Option<DeepgramChannel>,
}

#[derive(Debug, Deserialize)]
struct DeepgramChannel {
    #[serde(default)]
    alternatives: Vec<DeepgramAlternative>,
}

#[derive(Debug, Deserialize)]
struct DeepgramAlternative {
    #[serde(default)]
    transcript: String,
    #[serde(default)]
    confidence: Option<f32>,
}

struct DeepgramSession {
    engine_id: BackendId,
    language: Option<String>,
    audio_tx: mpsc::Sender<Vec<u8>>,
    close_tx: Option<tokio::sync::oneshot::Sender<()>>,
    reader: tokio::task::JoinHandle<Result<String>>,
    started: Instant,
    total_samples: u64,
    sample_rate: u32,
}

#[async_trait]
impl StreamingSession for DeepgramSession {
    async fn push_audio(&mut self, samples: &[f32], sample_rate: u32) -> Result<()> {
        self.sample_rate = sample_rate;
        self.total_samples += samples.len() as u64;
        let mut bytes = Vec::with_capacity(samples.len() * 2);
        for &s in samples {
            let pcm = (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
            bytes.extend_from_slice(&pcm.to_le_bytes());
        }
        self.audio_tx
            .send(bytes)
            .await
            .map_err(|_| AgamError::Asr("deepgram stream closed unexpectedly".into()))
    }

    async fn finish(mut self: Box<Self>) -> Result<Transcript> {
        if let Some(tx) = self.close_tx.take() {
            let _ = tx.send(());
        }
        drop(self.audio_tx);
        let text = self
            .reader
            .await
            .map_err(|e| AgamError::Asr(format!("deepgram reader task failed: {e}")))??;
        let duration_ms = if self.sample_rate > 0 {
            (self.total_samples * 1000) / self.sample_rate as u64
        } else {
            0
        };
        Ok(Transcript {
            text,
            language: self.language,
            duration_ms,
            latency_ms: self.started.elapsed().as_millis() as u64,
            engine: self.engine_id,
            segments: Vec::new(),
        })
    }

    fn cancel(mut self: Box<Self>) {
        self.close_tx.take();
        self.reader.abort();
    }
}

#[async_trait]
impl SpeechEngine for DeepgramStreamEngine {
    fn id(&self) -> BackendId {
        self.id.clone()
    }

    fn capabilities(&self) -> AsrCaps {
        AsrCaps {
            streaming: true,
            local: false,
            gpu_accelerated: true,
            timestamps: true,
            supported_languages: vec!["mul".into()],
        }
    }

    async fn is_available(&self) -> bool {
        (self.api_key_provider)().is_some_and(|k| !k.trim().is_empty())
    }

    async fn transcribe(
        &self,
        samples: &[f32],
        sample_rate: u32,
        opts: &AsrOptions,
    ) -> Result<Transcript> {
        let (tx, _rx) = mpsc::channel(8);
        let mut session = self.start_stream(opts, tx).await?;
        for chunk in samples.chunks(sample_rate as usize / 10) {
            session.push_audio(chunk, sample_rate).await?;
        }
        session.finish().await
    }

    async fn start_stream(
        &self,
        opts: &AsrOptions,
        partial_tx: mpsc::Sender<String>,
    ) -> Result<Box<dyn StreamingSession>> {
        let api_key = (self.api_key_provider)()
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| AgamError::PermissionDenied("Deepgram API key not configured".into()))?;

        let ws_url = self.build_ws_url(opts, 16_000)?;
        let mut req = ws_url
            .into_client_request()
            .map_err(|e| AgamError::Asr(format!("deepgram ws request build failed: {e}")))?;
        let auth_val = HeaderValue::from_str(&format!("Token {api_key}"))
            .map_err(|e| AgamError::Asr(format!("invalid deepgram auth header: {e}")))?;
        req.headers_mut().insert("Authorization", auth_val);

        let (ws_stream, _) = tokio_tungstenite::connect_async(req)
            .await
            .map_err(|e| AgamError::Asr(format!("deepgram ws connect failed: {e}")))?;

        let (mut write, mut read) = ws_stream.split();
        let (audio_tx, mut audio_rx) = mpsc::channel::<Vec<u8>>(32);
        let (close_tx, mut close_rx) = tokio::sync::oneshot::channel::<()>();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    maybe_chunk = audio_rx.recv() => {
                        match maybe_chunk {
                            Some(bytes) => {
                                if write.send(Message::Binary(bytes.into())).await.is_err() {
                                    break;
                                }
                            }
                            None => {
                                let _ = write.send(Message::Text(r#"{"type":"CloseStream"}"#.into())).await;
                                break;
                            }
                        }
                    }
                    _ = &mut close_rx => {
                        let _ = write.send(Message::Text(r#"{"type":"CloseStream"}"#.into())).await;
                        break;
                    }
                }
            }
            let _ = write.close().await;
        });

        let reader = tokio::spawn(async move {
            let mut finals = Vec::<String>::new();
            while let Some(msg_res) = read.next().await {
                let msg = match msg_res {
                    Ok(m) => m,
                    Err(e) => {
                        tracing::warn!(error = %e, "deepgram ws read error");
                        break;
                    }
                };
                match msg {
                    Message::Text(txt) => {
                        if let Ok(parsed) = serde_json::from_str::<DeepgramMessage>(&txt)
                            && let Some(alt) = parsed
                                .channel
                                .and_then(|c| c.alternatives.into_iter().next())
                        {
                            let t = alt.transcript.trim();
                            if !t.is_empty() {
                                if parsed.is_final {
                                    finals.push(t.to_string());
                                    let _ = partial_tx.try_send(finals.join(" "));
                                } else {
                                    let preview = if finals.is_empty() {
                                        t.to_string()
                                    } else {
                                        format!("{} {t}", finals.join(" "))
                                    };
                                    let _ = partial_tx.try_send(preview);
                                }
                            }
                            let _ = alt.confidence;
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            Ok(finals.join(" "))
        });

        Ok(Box::new(DeepgramSession {
            engine_id: self.id.clone(),
            language: opts.language.clone(),
            audio_tx,
            close_tx: Some(close_tx),
            reader,
            started: Instant::now(),
            total_samples: 0,
            sample_rate: 16_000,
        }))
    }
}

fn build_prompt(opts: &AsrOptions) -> Option<String> {
    match (&opts.initial_prompt, opts.hotwords.is_empty()) {
        (Some(p), true) => Some(p.clone()),
        (None, false) => Some(opts.hotwords.join(", ")),
        (Some(p), false) => Some(format!("{p} {}", opts.hotwords.join(", "))),
        (None, true) => None,
    }
}

/// Minimal pure-Rust mono 16-bit PCM WAV encoder so `agam-asr` needs no extra audio dep.
fn encode_pcm16_wav(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let file_len = 36 + data_len;
    let mut out = Vec::with_capacity(file_len as usize + 8);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&file_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for &s in samples {
        let pcm = (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
        out.extend_from_slice(&pcm.to_le_bytes());
    }
    out
}
