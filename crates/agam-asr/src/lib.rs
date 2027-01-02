#[cfg(feature = "asr-cloud")]
pub mod cloud;
#[cfg(any(test, feature = "test-utils"))]
pub mod mock;
pub mod registry;
#[cfg(feature = "asr-sherpa")]
pub mod sherpa;
#[cfg(feature = "asr-tinyasr")]
pub mod tinyasr;
#[cfg(feature = "asr-whisper")]
pub mod whisper;

#[cfg(feature = "asr-cloud")]
pub use cloud::{ApiKeyProvider, DeepgramStreamEngine, OpenAiCompatCloudEngine};
#[cfg(any(test, feature = "test-utils"))]
pub use mock::MockSpeechEngine;
pub use registry::{BackendRegistry, detect_iso639_1, supports_language};
#[cfg(feature = "asr-sherpa")]
pub use sherpa::{MoonshinePaths, ParakeetPaths, SherpaMoonshineEngine, SherpaParakeetEngine};
#[cfg(feature = "asr-tinyasr")]
pub use tinyasr::{TinyAsrConfig, TinyAsrEngine, default_tinyasr_threads};
#[cfg(feature = "asr-whisper")]
pub use whisper::{WhisperEngine, WhisperParamsConfig};

/// Construct a local [`TinyAsrEngine`] when `agam-asr` is built with the `asr-tinyasr` feature.
#[allow(clippy::too_many_arguments)]
pub fn try_tinyasr_engine(
    id: impl Into<BackendId>,
    tzf_path: impl Into<std::path::PathBuf>,
    vad_path: impl Into<std::path::PathBuf>,
    para_path: Option<std::path::PathBuf>,
    lid_path: Option<std::path::PathBuf>,
    default_language: impl Into<String>,
    supported_languages: Vec<String>,
    threads: Option<usize>,
    beam: Option<usize>,
    low_cpu: bool,
) -> Option<std::sync::Arc<dyn SpeechEngine>> {
    #[cfg(feature = "asr-tinyasr")]
    {
        let mut cfg = TinyAsrConfig::new(tzf_path, vad_path, default_language, supported_languages);
        cfg.para_path = para_path;
        cfg.lid_path = lid_path;
        cfg.threads = threads;
        if let Some(b) = beam {
            cfg.beam = b.max(1);
        }
        cfg.low_cpu = low_cpu;
        Some(std::sync::Arc::new(TinyAsrEngine::new(id, cfg)))
    }
    #[cfg(not(feature = "asr-tinyasr"))]
    {
        let _ = (
            id,
            tzf_path,
            vad_path,
            para_path,
            lid_path,
            default_language,
            supported_languages,
            threads,
            beam,
            low_cpu,
        );
        None
    }
}

/// Construct a local [`WhisperEngine`] when `agam-asr` is built with the `asr-whisper` feature.
/// Returns `None` on builds without `asr-whisper` so downstream crates like `agam-engine`
/// can register local Whisper models automatically via Cargo feature unification.
pub fn try_whisper_engine(
    id: impl Into<BackendId>,
    model_path: impl Into<std::path::PathBuf>,
    use_gpu: bool,
) -> Option<std::sync::Arc<dyn SpeechEngine>> {
    #[cfg(feature = "asr-whisper")]
    {
        Some(std::sync::Arc::new(WhisperEngine::new(
            id, model_path, use_gpu,
        )))
    }
    #[cfg(not(feature = "asr-whisper"))]
    {
        let _ = (id, model_path, use_gpu);
        None
    }
}

use agam_core::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

/// Strongly typed identifier for an ASR backend (e.g., `"sherpa-parakeet"`, `"whisper-turbo"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BackendId(pub String);

impl BackendId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for BackendId {
    fn from(s: &str) -> Self {
        Self(s.to_string())
    }
}

impl From<String> for BackendId {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl std::fmt::Display for BackendId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Capabilities advertised by an ASR backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsrCaps {
    pub streaming: bool,
    pub local: bool,
    pub gpu_accelerated: bool,
    pub timestamps: bool,
    pub supported_languages: Vec<String>,
}

/// Per-request transcription options.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AsrOptions {
    pub language: Option<String>,
    pub initial_prompt: Option<String>,
    pub hotwords: Vec<String>,
    pub enable_timestamps: bool,
}

/// A timestamped segment within a transcript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub confidence: Option<f32>,
}

/// Complete transcription result returned by a `SpeechEngine`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub text: String,
    pub language: Option<String>,
    pub duration_ms: u64,
    pub latency_ms: u64,
    pub engine: BackendId,
    pub segments: Vec<TranscriptSegment>,
}

/// Live streaming transcription session accepting incremental 16 kHz mono PCM chunks.
#[async_trait]
pub trait StreamingSession: Send {
    async fn push_audio(&mut self, samples: &[f32], sample_rate: u32) -> Result<()>;
    async fn finish(self: Box<Self>) -> Result<Transcript>;
    fn cancel(self: Box<Self>);
}

/// Unified ASR backend interface implemented by local and cloud speech engines.
#[async_trait]
pub trait SpeechEngine: Send + Sync {
    fn id(&self) -> BackendId;
    fn capabilities(&self) -> AsrCaps;
    async fn is_available(&self) -> bool;

    async fn transcribe(
        &self,
        samples: &[f32],
        sample_rate: u32,
        opts: &AsrOptions,
    ) -> Result<Transcript>;

    /// Transcribe with a cooperative cancellation flag. Engines supporting native mid-inference
    /// abort (such as `WhisperEngine` via `set_abort_callback_safe`) override this method.
    async fn transcribe_cancellable(
        &self,
        samples: &[f32],
        sample_rate: u32,
        opts: &AsrOptions,
        _cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Transcript> {
        self.transcribe(samples, sample_rate, opts).await
    }

    async fn start_stream(
        &self,
        opts: &AsrOptions,
        partial_tx: mpsc::Sender<String>,
    ) -> Result<Box<dyn StreamingSession>>;

    /// Optional hint allowing idle local engines to release model weights from memory.
    async fn unload(&self) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agam_core::AsrConfig;
    use std::sync::Arc;
    use std::time::Duration;

    #[tokio::test]
    async fn registry_hot_swap_and_per_app_routing() {
        let primary = Arc::new(MockSpeechEngine::new("primary", "hello from primary"));
        let secondary = Arc::new(MockSpeechEngine::new("secondary", "hello from secondary"));

        let reg = BackendRegistry::new(primary);
        reg.register(secondary);

        assert_eq!(reg.active().id(), BackendId::from("primary"));
        reg.set_active(&BackendId::from("secondary")).unwrap();
        assert_eq!(reg.active().id(), BackendId::from("secondary"));

        let mut cfg = AsrConfig {
            default: "primary".into(),
            fallback: "secondary".into(),
            ..Default::default()
        };
        cfg.per_app.insert("Code".into(), "secondary".into());

        let tx_code = reg
            .transcribe_with_routing(
                &cfg,
                Some("code"),
                &[0.0; 160],
                16_000,
                &AsrOptions::default(),
            )
            .await
            .unwrap();
        assert_eq!(tx_code.engine, BackendId::from("secondary"));

        let tx_other = reg
            .transcribe_with_routing(
                &cfg,
                Some("Slack"),
                &[0.0; 160],
                16_000,
                &AsrOptions::default(),
            )
            .await
            .unwrap();
        assert_eq!(tx_other.engine, BackendId::from("primary"));
    }

    #[tokio::test]
    async fn registry_falls_back_on_error_and_unsupported_language() {
        let en_only = Arc::new(
            MockSpeechEngine::new(
                "en-only",
                "Bonjour tout le monde, comment allez-vous aujourd'hui?",
            )
            .with_languages(vec!["en"]),
        );
        let multi = Arc::new(
            MockSpeechEngine::new("multi", "Bonjour tout le monde")
                .with_languages(vec!["mul"])
                .with_response_language("fr"),
        );

        let reg = BackendRegistry::new(Arc::clone(&en_only) as Arc<dyn SpeechEngine>);
        reg.register(Arc::clone(&multi) as Arc<dyn SpeechEngine>);
        reg.set_fallback(&BackendId::from("multi")).unwrap();

        let cfg = AsrConfig {
            default: "en-only".into(),
            fallback: "multi".into(),
            ..Default::default()
        };

        // Pre-route when caller explicitly requests Spanish.
        let opts_es = AsrOptions {
            language: Some("es".into()),
            ..Default::default()
        };
        let tx = reg
            .transcribe_with_routing(&cfg, None, &[0.0; 160], 16_000, &opts_es)
            .await
            .unwrap();
        assert_eq!(tx.engine, BackendId::from("multi"));

        // Post-route when `whatlang` detects French on an English-only primary engine.
        let tx_fr = reg
            .transcribe_with_routing(&cfg, None, &[0.0; 160], 16_000, &AsrOptions::default())
            .await
            .unwrap();
        assert_eq!(tx_fr.engine, BackendId::from("multi"));

        // Error fallback.
        en_only.set_fail(true);
        let tx_err_fb = reg
            .transcribe_with_routing(&cfg, None, &[0.0; 160], 16_000, &AsrOptions::default())
            .await
            .unwrap();
        assert_eq!(tx_err_fb.engine, BackendId::from("multi"));
    }

    #[tokio::test]
    async fn registry_idle_unload_calls_unload_hook() {
        let engine = Arc::new(MockSpeechEngine::new("idle-test", "ok"));
        let reg = BackendRegistry::new(Arc::clone(&engine) as Arc<dyn SpeechEngine>);
        let unloaded = reg.unload_idle(Duration::ZERO).await;
        assert_eq!(unloaded, vec![BackendId::from("idle-test")]);
        assert_eq!(engine.unload_count(), 1);
    }

    #[cfg(feature = "asr-cloud")]
    #[tokio::test]
    async fn cloud_openai_compat_multipart_transcribe() {
        use wiremock::matchers::{header, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/audio/transcriptions"))
            .and(header("authorization", "Bearer test-secret-key"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "text": "hello from cloud",
                "language": "en",
                "segments": [
                    {"start": 0.0, "end": 1.25, "text": "hello from cloud"}
                ]
            })))
            .mount(&server)
            .await;

        let engine = OpenAiCompatCloudEngine::new(
            "cloud-openai",
            server.uri(),
            "whisper-1",
            Arc::new(|| Some("test-secret-key".into())),
        )
        .unwrap();

        assert!(engine.is_available().await);
        let opts = AsrOptions {
            language: Some("en".into()),
            hotwords: vec!["Agam".into(), "Slint".into()],
            enable_timestamps: true,
            ..Default::default()
        };
        let tx = engine
            .transcribe(&[0.0f32; 1600], 16_000, &opts)
            .await
            .unwrap();
        assert_eq!(tx.text, "hello from cloud");
        assert_eq!(tx.language.as_deref(), Some("en"));
        assert_eq!(tx.segments.len(), 1);
        assert_eq!(tx.segments[0].end_ms, 1250);
    }
}
