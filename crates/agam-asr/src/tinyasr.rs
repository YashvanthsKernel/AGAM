use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;
use std::time::Instant;

use agam_core::{AgamError, Result};
use async_trait::async_trait;
use tinyasr::{
    DEFAULT_BEAM, DEFAULT_CONTEXT_SCORE, Event, Models, Options, SAMPLE_RATE, Session,
    Transcription, Word,
};
use tokio::sync::{Mutex, RwLock, mpsc, oneshot};

use crate::{
    AsrCaps, AsrOptions, BackendId, SpeechEngine, StreamingSession, Transcript, TranscriptSegment,
};

/// Physical-core-friendly default thread count for TinyASR CPU inference.
/// Clamped to `2..=4` because TinyASR's INT4 Zipformer hits peak efficiency at 2–4 cores
/// without spinning extra laptop efficiency cores.
pub fn default_tinyasr_threads() -> usize {
    let logical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    (logical / 2).clamp(2, 4)
}

/// Configuration for a local [`TinyAsrEngine`] instance backed by an official INT4 `.tzf` pack.
#[derive(Debug, Clone)]
pub struct TinyAsrConfig {
    /// Path to unpacked `.tzf` recognizer (e.g. `en-ru-uk.tzf`, `ta-te-kn-ml.tzf`).
    pub tzf_path: PathBuf,
    /// Path to unpacked `silero_vad.onnx` (v5 or v6).
    pub vad_path: PathBuf,
    /// Optional path to unpacked `tinypar.tpar` paragraph/line-break model.
    pub para_path: Option<PathBuf>,
    /// Optional path to unpacked `tinylid.bin` spoken-language detector.
    pub lid_path: Option<PathBuf>,
    /// Default language code within the `.tzf` pack (used when `opts.language` is `None`).
    pub default_language: String,
    /// Language codes advertised in [`AsrCaps::supported_languages`].
    pub supported_languages: Vec<String>,
    /// Number of worker threads (`None` auto-selects via [`default_tinyasr_threads`]).
    pub threads: Option<usize>,
    /// Beam width for full-context second-pass decoding (`1` = greedy, default `4`).
    pub beam: usize,
    /// Enable TinyASR low-CPU live streaming schedule for low-power laptops.
    pub low_cpu: bool,
}

impl TinyAsrConfig {
    pub fn new(
        tzf_path: impl Into<PathBuf>,
        vad_path: impl Into<PathBuf>,
        default_language: impl Into<String>,
        supported_languages: Vec<String>,
    ) -> Self {
        Self {
            tzf_path: tzf_path.into(),
            vad_path: vad_path.into(),
            para_path: None,
            lid_path: None,
            default_language: default_language.into(),
            supported_languages,
            threads: None,
            beam: DEFAULT_BEAM,
            low_cpu: false,
        }
    }
}

/// Format TinyASR words into display text, omitting the space before `w.join == true` tokens.
pub fn format_words(words: &[Word]) -> String {
    let mut out = String::new();
    for w in words {
        let t = w.text.trim();
        if t.is_empty() {
            continue;
        }
        if !out.is_empty() && !w.join {
            out.push(' ');
        }
        out.push_str(t);
    }
    out
}

/// Convert TinyASR words into Agam [`TranscriptSegment`] entries (millisecond bounds).
fn words_to_segments(words: &[Word]) -> Vec<TranscriptSegment> {
    words
        .iter()
        .filter(|w| !w.text.trim().is_empty())
        .map(|w| TranscriptSegment {
            start_ms: (w.start.max(0.0) * 1000.0).round() as u64,
            end_ms: (w.end.max(w.start.max(0.0)) * 1000.0).round() as u64,
            text: w.text.trim().to_string(),
            confidence: None,
        })
        .collect()
}

/// Resolve the single language code required by TinyASR from request options and pack langs.
fn resolve_language(requested: Option<&str>, default_lang: &str, model_langs: &[&str]) -> String {
    let matches_pack = |code: &str| -> Option<String> {
        let req = code.trim();
        if req.is_empty() || req.eq_ignore_ascii_case("auto") {
            return None;
        }
        let req_norm = req.to_ascii_lowercase().replace('_', "-");
        let req_base = req_norm.split('-').next().unwrap_or(&req_norm);
        // Exact match first, then base subtag match.
        model_langs
            .iter()
            .find(|l| l.to_ascii_lowercase().replace('_', "-") == req_norm)
            .or_else(|| {
                model_langs.iter().find(|l| {
                    let ln = l.to_ascii_lowercase().replace('_', "-");
                    let lbase = ln.split('-').next().unwrap_or(&ln);
                    lbase == req_base
                })
            })
            .map(|s| (*s).to_string())
    };

    if let Some(req) = requested
        && let Some(found) = matches_pack(req)
    {
        return found;
    }
    if let Some(found) = matches_pack(default_lang) {
        return found;
    }
    model_langs
        .first()
        .map(|s| (*s).to_string())
        .unwrap_or_else(|| default_lang.to_string())
}

/// Apply optional context biasing phrases/prompts to a live session or file transcription.
fn apply_session_context(session: &mut Session<'_>, opts: &AsrOptions) {
    if !opts.hotwords.is_empty() {
        let refs: Vec<&str> = opts
            .hotwords
            .iter()
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
            .collect();
        if !refs.is_empty() {
            session.set_context_phrases(&refs, DEFAULT_CONTEXT_SCORE);
            return;
        }
    }
    if let Some(prompt) = opts.initial_prompt.as_deref()
        && !prompt.trim().is_empty()
    {
        session.set_context(&[(prompt, 1.0)], DEFAULT_CONTEXT_SCORE);
    }
}

fn apply_file_context(tx: &mut Transcription<'_>, opts: &AsrOptions) {
    if !opts.hotwords.is_empty() {
        let refs: Vec<&str> = opts
            .hotwords
            .iter()
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
            .collect();
        if !refs.is_empty() {
            tx.set_context_phrases(&refs, DEFAULT_CONTEXT_SCORE);
            return;
        }
    }
    if let Some(prompt) = opts.initial_prompt.as_deref()
        && !prompt.trim().is_empty()
    {
        tx.set_context(&[(prompt, 1.0)], DEFAULT_CONTEXT_SCORE);
    }
}

/// Native Rust ASR engine backed by Telegram TinyASR (INT4 Zipformer/Zapformer RNN-T/TDT).
///
/// Supports:
/// - Lazy non-blocking model loading (`spawn_blocking`) and zero-contention `unload()`.
/// - Real-time streaming partial transcription via a dedicated bounded worker thread.
/// - Full-context beam-search second-pass refinement on `StreamingSession::finish()`.
/// - Cancellable chunked full-context batch transcription with constant ~2–3 MiB audio RAM.
/// - Optional `tinypar` paragraph formatting and `tinylid` spoken-language detection.
pub struct TinyAsrEngine {
    id: BackendId,
    cfg: TinyAsrConfig,
    loaded: Arc<RwLock<Option<Arc<Models>>>>,
    lid: Arc<Mutex<Option<tinyasr::lid::Model>>>,
}

impl TinyAsrEngine {
    pub fn new(id: impl Into<BackendId>, cfg: TinyAsrConfig) -> Self {
        Self {
            id: id.into(),
            cfg,
            loaded: Arc::new(RwLock::new(None)),
            lid: Arc::new(Mutex::new(None)),
        }
    }

    pub fn config(&self) -> &TinyAsrConfig {
        &self.cfg
    }

    /// Explicitly load model weights (blocking offloaded to Tokio blocking pool)
    /// and return cold-load latency in milliseconds.
    pub async fn preload(&self) -> Result<u64> {
        let started = Instant::now();
        let _ = self.ensure_loaded().await?;
        Ok(started.elapsed().as_millis() as u64)
    }

    /// Whether the engine currently holds model weights in RAM.
    pub async fn is_loaded(&self) -> bool {
        self.loaded.read().await.is_some()
    }

    async fn ensure_loaded(&self) -> Result<Arc<Models>> {
        if let Some(models) = self.loaded.read().await.as_ref() {
            return Ok(Arc::clone(models));
        }
        let mut guard = self.loaded.write().await;
        if let Some(models) = guard.as_ref() {
            return Ok(Arc::clone(models));
        }

        let tzf = self.cfg.tzf_path.clone();
        let vad = self.cfg.vad_path.clone();
        let para = self.cfg.para_path.clone();
        let threads = self.cfg.threads.unwrap_or_else(default_tinyasr_threads);

        let models = tokio::task::spawn_blocking(move || -> Result<Arc<Models>> {
            if !tzf.is_file() {
                return Err(AgamError::Asr(format!(
                    "tinyasr model file not found: {}",
                    tzf.display()
                )));
            }
            if !vad.is_file() {
                return Err(AgamError::Asr(format!(
                    "tinyasr requires silero_vad.onnx at {}",
                    vad.display()
                )));
            }
            let mut m = Models::load_file(&tzf, &vad)
                .map_err(|e| AgamError::Asr(format!("failed to load tinyasr model: {e}")))?;
            if let Some(para_path) = para.as_deref()
                && para_path.is_file()
                && let Err(e) = m.set_para_file(Some(para_path))
            {
                tracing::warn!(path = %para_path.display(), error = %e, "failed to load optional tinypar model");
            }
            m.set_threads(threads);
            Ok(Arc::new(m))
        })
        .await
        .map_err(|e| AgamError::Asr(format!("tinyasr loader panicked: {e}")))??;

        *guard = Some(Arc::clone(&models));
        Ok(models)
    }

    async fn detect_language_if_auto(
        &self,
        models: &Models,
        samples: &[f32],
        requested: Option<&str>,
    ) -> String {
        let model_langs = models.langs();
        if let Some(req) = requested {
            let trimmed = req.trim();
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("auto") {
                return resolve_language(Some(trimmed), &self.cfg.default_language, &model_langs);
            }
        }
        // Only run optional tinylid when explicitly configured, installed, and multi-language pack.
        if model_langs.len() > 1
            && let Some(lid_path) = self.cfg.lid_path.as_deref()
            && lid_path.is_file()
            && samples.len() >= SAMPLE_RATE as usize
        {
            let mut lid_guard = self.lid.lock().await;
            if lid_guard.is_none() {
                let lid_bytes = std::fs::read(lid_path).ok();
                let vad_bytes = std::fs::read(&self.cfg.vad_path).ok();
                if let Some(lb) = lid_bytes
                    && let Ok(mut det) = tinyasr::lid::Model::from_bytes(&lb)
                {
                    if let Some(vb) = vad_bytes {
                        let _ = det.set_vad(&vb);
                    }
                    *lid_guard = Some(det);
                }
            }
            if let Some(det) = lid_guard.as_mut() {
                let candidates: Vec<&str> = model_langs.clone();
                if let Some((lang, prob)) = det.detect(samples, &candidates)
                    && prob >= 0.4
                {
                    return lang;
                }
            }
        }
        resolve_language(None, &self.cfg.default_language, &model_langs)
    }
}

enum StreamMsg {
    Push(Vec<f32>),
    Finish(oneshot::Sender<Result<Transcript>>),
    Cancel,
}

/// Non-blocking streaming session backed by a dedicated OS thread running `tinyasr::Session`.
pub struct TinyAsrStreamSession {
    tx: Option<std_mpsc::SyncSender<StreamMsg>>,
    cancel_flag: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

#[async_trait]
impl StreamingSession for TinyAsrStreamSession {
    async fn push_audio(&mut self, samples: &[f32], sample_rate: u32) -> Result<()> {
        if samples.is_empty() {
            return Ok(());
        }
        if sample_rate != SAMPLE_RATE {
            return Err(AgamError::Asr(format!(
                "tinyasr expects {SAMPLE_RATE} Hz mono PCM, got {sample_rate} Hz"
            )));
        }
        let Some(tx) = self.tx.as_ref() else {
            return Err(AgamError::Asr("tinyasr stream already closed".into()));
        };
        let chunk = samples.to_vec();
        match tx.try_send(StreamMsg::Push(chunk)) {
            Ok(()) => Ok(()),
            Err(std_mpsc::TrySendError::Full(msg)) => {
                // Avoid stalling the engine actor loop: yield briefly and wait on blocking pool.
                let tx_cloned = tx.clone();
                tokio::task::spawn_blocking(move || tx_cloned.send(msg))
                    .await
                    .map_err(|e| AgamError::Asr(format!("tinyasr enqueue panicked: {e}")))?
                    .map_err(|_| AgamError::Asr("tinyasr stream worker exited".into()))
            }
            Err(std_mpsc::TrySendError::Disconnected(_)) => {
                Err(AgamError::Asr("tinyasr stream worker disconnected".into()))
            }
        }
    }

    async fn finish(mut self: Box<Self>) -> Result<Transcript> {
        let Some(tx) = self.tx.take() else {
            return Err(AgamError::Asr("tinyasr stream already finished".into()));
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        if tx.send(StreamMsg::Finish(reply_tx)).is_err() {
            return Err(AgamError::Asr(
                "tinyasr stream worker exited before finish".into(),
            ));
        }
        drop(tx);
        let res = reply_rx
            .await
            .map_err(|_| AgamError::Asr("tinyasr stream worker dropped finish reply".into()))?;
        if let Some(handle) = self.worker.take() {
            let _ = tokio::task::spawn_blocking(move || handle.join()).await;
        }
        res
    }

    fn cancel(mut self: Box<Self>) {
        self.cancel_flag.store(true, Ordering::Release);
        if let Some(tx) = self.tx.take() {
            let _ = tx.try_send(StreamMsg::Cancel);
        }
        // Detach worker cleanly so cancellation is instantaneous on the actor loop.
        let _ = self.worker.take();
    }
}

impl Drop for TinyAsrStreamSession {
    fn drop(&mut self) {
        self.cancel_flag.store(true, Ordering::Release);
        if let Some(tx) = self.tx.take() {
            let _ = tx.try_send(StreamMsg::Cancel);
        }
    }
}

fn apply_stream_events(
    events: Vec<Event>,
    committed: &mut Vec<Word>,
    open_words: &mut Vec<Word>,
    tail_words: &mut Vec<Word>,
    partial_tx: &mpsc::Sender<String>,
) {
    let mut changed = false;
    for ev in events {
        match ev {
            Event::Commit(ws) => {
                committed.extend(ws);
                open_words.clear();
                tail_words.clear();
                changed = true;
            }
            Event::Replace(ws) => {
                *committed = ws;
                open_words.clear();
                tail_words.clear();
                changed = true;
            }
            Event::Partial { open, tail } => {
                *open_words = open;
                *tail_words = tail;
                changed = true;
            }
            Event::Eou { .. } => {}
        }
    }
    if changed {
        let mut combined =
            Vec::with_capacity(committed.len() + open_words.len() + tail_words.len());
        combined.extend_from_slice(committed);
        combined.extend_from_slice(open_words);
        combined.extend_from_slice(tail_words);
        let text = format_words(&combined);
        if !text.is_empty() {
            let _ = partial_tx.try_send(text);
        }
    }
}

#[async_trait]
impl SpeechEngine for TinyAsrEngine {
    fn id(&self) -> BackendId {
        self.id.clone()
    }

    fn capabilities(&self) -> AsrCaps {
        AsrCaps {
            streaming: true,
            local: true,
            gpu_accelerated: false,
            timestamps: true,
            supported_languages: self.cfg.supported_languages.clone(),
        }
    }

    async fn is_available(&self) -> bool {
        self.cfg.tzf_path.is_file() && self.cfg.vad_path.is_file()
    }

    async fn transcribe(
        &self,
        samples: &[f32],
        sample_rate: u32,
        opts: &AsrOptions,
    ) -> Result<Transcript> {
        self.transcribe_cancellable(samples, sample_rate, opts, Arc::new(AtomicBool::new(false)))
            .await
    }

    async fn transcribe_cancellable(
        &self,
        samples: &[f32],
        sample_rate: u32,
        opts: &AsrOptions,
        cancel: Arc<AtomicBool>,
    ) -> Result<Transcript> {
        if sample_rate != SAMPLE_RATE {
            return Err(AgamError::Asr(format!(
                "tinyasr expects {SAMPLE_RATE} Hz mono PCM, got {sample_rate} Hz"
            )));
        }
        if cancel.load(Ordering::Acquire) {
            return Err(AgamError::Cancelled);
        }
        let duration_ms = (samples.len() as u64 * 1000) / u64::from(sample_rate);
        if samples.is_empty() {
            return Ok(Transcript {
                text: String::new(),
                language: opts.language.clone(),
                duration_ms: 0,
                latency_ms: 0,
                engine: self.id.clone(),
                segments: Vec::new(),
            });
        }

        let models = self.ensure_loaded().await?;
        let lang = self
            .detect_language_if_auto(&models, samples, opts.language.as_deref())
            .await;
        let opts_owned = opts.clone();
        let pcm = samples.to_vec();
        let beam = self.cfg.beam.max(1);
        let engine_id = self.id.clone();

        tokio::task::spawn_blocking(move || -> Result<Transcript> {
            let started = Instant::now();
            let mut tx = Transcription::new(&models, &lang, beam)
                .map_err(|e| AgamError::Asr(format!("tinyasr transcription init failed: {e}")))?;
            apply_file_context(&mut tx, &opts_owned);

            let mut all_words: Vec<Word> = Vec::new();
            let chunk_size = SAMPLE_RATE as usize * 4; // 4 s chunks keep RAM bounded
            for chunk in pcm.chunks(chunk_size) {
                if cancel.load(Ordering::Acquire) {
                    return Err(AgamError::Cancelled);
                }
                tx.push(chunk);
                for piece in tx.by_ref() {
                    if cancel.load(Ordering::Acquire) {
                        return Err(AgamError::Cancelled);
                    }
                    all_words.extend(piece);
                }
            }
            if cancel.load(Ordering::Acquire) {
                return Err(AgamError::Cancelled);
            }
            tx.finish();
            for piece in tx.by_ref() {
                if cancel.load(Ordering::Acquire) {
                    return Err(AgamError::Cancelled);
                }
                all_words.extend(piece);
            }

            let text = format_words(&all_words);
            let segments = if opts_owned.enable_timestamps {
                words_to_segments(&all_words)
            } else {
                Vec::new()
            };
            Ok(Transcript {
                text,
                language: Some(lang),
                duration_ms,
                latency_ms: started.elapsed().as_millis() as u64,
                engine: engine_id,
                segments,
            })
        })
        .await
        .map_err(|e| AgamError::Asr(format!("tinyasr worker panicked: {e}")))?
    }

    async fn start_stream(
        &self,
        opts: &AsrOptions,
        partial_tx: mpsc::Sender<String>,
    ) -> Result<Box<dyn StreamingSession>> {
        let models = self.ensure_loaded().await?;
        let model_langs = models.langs();
        let lang = resolve_language(
            opts.language.as_deref(),
            &self.cfg.default_language,
            &model_langs,
        );
        let opts_owned = opts.clone();
        let beam = self.cfg.beam.max(1);
        let low_cpu = self.cfg.low_cpu;
        let engine_id = self.id.clone();

        let (tx, rx) = std_mpsc::sync_channel::<StreamMsg>(64);
        let (init_tx, init_rx) = oneshot::channel::<Result<()>>();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel_flag);

        let worker = std::thread::Builder::new()
            .name("tinyasr-stream".into())
            .spawn(move || {
                let s_opts = Options {
                    beam,
                    low_cpu,
                    ..Default::default()
                };
                let mut session = match Session::new(&models, &lang, s_opts) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = init_tx.send(Err(AgamError::Asr(format!(
                            "tinyasr session init failed: {e}"
                        ))));
                        return;
                    }
                };
                apply_session_context(&mut session, &opts_owned);
                let _ = init_tx.send(Ok(()));

                let mut committed: Vec<Word> = Vec::new();
                let mut open_words: Vec<Word> = Vec::new();
                let mut tail_words: Vec<Word> = Vec::new();
                let mut total_samples: u64 = 0;

                while let Ok(msg) = rx.recv() {
                    if worker_cancel.load(Ordering::Acquire) {
                        return;
                    }
                    match msg {
                        StreamMsg::Push(pcm) => {
                            total_samples = total_samples.saturating_add(pcm.len() as u64);
                            let events = session.push(&pcm);
                            apply_stream_events(
                                events,
                                &mut committed,
                                &mut open_words,
                                &mut tail_words,
                                &partial_tx,
                            );
                        }
                        StreamMsg::Finish(reply_tx) => {
                            let finish_started = Instant::now();
                            let events = session.finish();
                            for ev in events {
                                match ev {
                                    Event::Commit(ws) => {
                                        committed.extend(ws);
                                        open_words.clear();
                                        tail_words.clear();
                                    }
                                    Event::Replace(ws) => {
                                        committed = ws;
                                        open_words.clear();
                                        tail_words.clear();
                                    }
                                    Event::Partial { open, tail } => {
                                        open_words = open;
                                        tail_words = tail;
                                    }
                                    Event::Eou { .. } => {}
                                }
                            }
                            let text = format_words(&committed);
                            let segments = if opts_owned.enable_timestamps {
                                words_to_segments(&committed)
                            } else {
                                Vec::new()
                            };
                            let duration_ms = (total_samples * 1000) / u64::from(SAMPLE_RATE);
                            let _ = reply_tx.send(Ok(Transcript {
                                text,
                                language: Some(lang),
                                duration_ms,
                                latency_ms: finish_started.elapsed().as_millis() as u64,
                                engine: engine_id,
                                segments,
                            }));
                            return;
                        }
                        StreamMsg::Cancel => return,
                    }
                }
            })
            .map_err(|e| AgamError::Asr(format!("failed to spawn tinyasr stream thread: {e}")))?;

        init_rx
            .await
            .map_err(|_| AgamError::Asr("tinyasr stream thread exited during init".into()))??;

        Ok(Box::new(TinyAsrStreamSession {
            tx: Some(tx),
            cancel_flag,
            worker: Some(worker),
        }))
    }

    async fn unload(&self) -> Result<()> {
        // Non-blocking with respect to in-flight inference (which holds its own Arc<Models>).
        let mut guard = self.loaded.write().await;
        *guard = None;
        let mut lid_guard = self.lid.lock().await;
        *lid_guard = None;
        Ok(())
    }
}

/// Optional helper inspecting paths for a local TinyASR model directory.
pub fn tinyasr_model_ready(tzf_path: &Path, vad_path: &Path) -> bool {
    tzf_path.is_file() && vad_path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_words_respects_join_flag() {
        let words = vec![
            Word {
                text: "Hello".into(),
                start: 0.0,
                end: 0.3,
                join: false,
            },
            Word {
                text: "world,".into(),
                start: 0.3,
                end: 0.7,
                join: false,
            },
            Word {
                text: "中".into(),
                start: 0.8,
                end: 1.0,
                join: false,
            },
            Word {
                text: "文".into(),
                start: 1.0,
                end: 1.2,
                join: true,
            },
        ];
        assert_eq!(format_words(&words), "Hello world, 中文");
    }

    #[test]
    fn resolve_language_handles_exact_base_and_fallback() {
        let langs = ["en", "ru", "uk"];
        assert_eq!(resolve_language(Some("en"), "en", &langs), "en");
        assert_eq!(resolve_language(Some("en-US"), "en", &langs), "en");
        assert_eq!(resolve_language(Some("uk_UA"), "en", &langs), "uk");
        assert_eq!(resolve_language(Some("auto"), "en", &langs), "en");
        assert_eq!(resolve_language(None, "ru", &langs), "ru");
        assert_eq!(resolve_language(Some("ta"), "en", &langs), "en");

        let hi_langs = ["hi", "hi-Deva", "mr", "mr-Deva", "ur"];
        assert_eq!(
            resolve_language(Some("hi-Deva"), "hi", &hi_langs),
            "hi-Deva"
        );
        assert_eq!(resolve_language(Some("hi-IN"), "hi", &hi_langs), "hi");
    }

    #[test]
    fn default_threads_clamped_to_2_through_4() {
        let t = default_tinyasr_threads();
        assert!((2..=4).contains(&t), "unexpected thread count {t}");
    }

    #[tokio::test]
    async fn unavailable_when_model_files_missing() {
        let engine = TinyAsrEngine::new(
            "tinyasr-test-missing",
            TinyAsrConfig::new(
                "nonexistent/en-ru-uk.tzf",
                "nonexistent/silero_vad.onnx",
                "en",
                vec!["en".into(), "ru".into(), "uk".into()],
            ),
        );
        assert!(!engine.is_available().await);
        assert!(engine.capabilities().streaming);
        assert!(engine.capabilities().local);
        assert!(!engine.capabilities().gpu_accelerated);
        assert!(engine.unload().await.is_ok());
    }
}
