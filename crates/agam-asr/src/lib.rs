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
