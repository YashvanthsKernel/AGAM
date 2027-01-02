use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use agam_core::{AgamError, Result};
use async_trait::async_trait;
use tokio::sync::mpsc;

use crate::{AsrCaps, AsrOptions, BackendId, SpeechEngine, StreamingSession, Transcript};

/// Lightweight mock `SpeechEngine` for unit and integration tests.
pub struct MockSpeechEngine {
    id: BackendId,
    caps: AsrCaps,
    response: String,
    language: Option<String>,
    fail: AtomicBool,
    available: AtomicBool,
    calls: Arc<AtomicUsize>,
    unloads: Arc<AtomicUsize>,
}

impl MockSpeechEngine {
    pub fn new(id: impl Into<BackendId>, response: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            caps: AsrCaps {
                streaming: true,
                local: true,
                gpu_accelerated: false,
                timestamps: false,
                supported_languages: vec!["en".into()],
            },
            response: response.into(),
            language: None,
            fail: AtomicBool::new(false),
            available: AtomicBool::new(true),
            calls: Arc::new(AtomicUsize::new(0)),
            unloads: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn with_languages(mut self, langs: Vec<&str>) -> Self {
        self.caps.supported_languages = langs.into_iter().map(str::to_string).collect();
        self
    }

    pub fn with_response_language(mut self, lang: impl Into<String>) -> Self {
        self.language = Some(lang.into());
        self
    }

    pub fn set_fail(&self, fail: bool) {
        self.fail.store(fail, Ordering::Release);
    }

    pub fn set_available(&self, available: bool) {
        self.available.store(available, Ordering::Release);
    }

    pub fn call_count(&self) -> usize {
        self.calls.load(Ordering::Acquire)
    }

    pub fn unload_count(&self) -> usize {
        self.unloads.load(Ordering::Acquire)
    }
}

struct MockStream {
    id: BackendId,
    response: String,
    partial_tx: mpsc::Sender<String>,
}

#[async_trait]
impl StreamingSession for MockStream {
    async fn push_audio(&mut self, _samples: &[f32], _sample_rate: u32) -> Result<()> {
        let _ = self.partial_tx.try_send(self.response.clone());
        Ok(())
    }

    async fn finish(self: Box<Self>) -> Result<Transcript> {
        Ok(Transcript {
            text: self.response,
            language: Some("en".into()),
            duration_ms: 0,
            latency_ms: 1,
            engine: self.id,
            segments: Vec::new(),
        })
    }

    fn cancel(self: Box<Self>) {}
}

#[async_trait]
impl SpeechEngine for MockSpeechEngine {
    fn id(&self) -> BackendId {
        self.id.clone()
    }

    fn capabilities(&self) -> AsrCaps {
        self.caps.clone()
    }

    async fn is_available(&self) -> bool {
        self.available.load(Ordering::Acquire)
    }

    async fn transcribe(
        &self,
        samples: &[f32],
        sample_rate: u32,
        _opts: &AsrOptions,
    ) -> Result<Transcript> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        if self.fail.load(Ordering::Acquire) {
            return Err(AgamError::Asr(format!("mock engine '{}' failed", self.id)));
        }
        let duration_ms = if sample_rate > 0 {
            (samples.len() as u64 * 1000) / sample_rate as u64
        } else {
            0
        };
        Ok(Transcript {
            text: self.response.clone(),
            language: self.language.clone(),
            duration_ms,
            latency_ms: 1,
            engine: self.id.clone(),
            segments: Vec::new(),
        })
    }

    async fn start_stream(
        &self,
        _opts: &AsrOptions,
        partial_tx: mpsc::Sender<String>,
    ) -> Result<Box<dyn StreamingSession>> {
        if self.fail.load(Ordering::Acquire) {
            return Err(AgamError::Asr(format!("mock engine '{}' failed", self.id)));
        }
        Ok(Box::new(MockStream {
            id: self.id.clone(),
            response: self.response.clone(),
            partial_tx,
        }))
    }

    async fn unload(&self) -> Result<()> {
        self.unloads.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
}
