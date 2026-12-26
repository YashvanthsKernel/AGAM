use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use agam_core::{AgamError, Result};
use async_trait::async_trait;
use sherpa_rs::moonshine::{MoonshineConfig, MoonshineRecognizer};
use sherpa_rs::transducer::{TransducerConfig, TransducerRecognizer};
use tokio::sync::mpsc;

use crate::{AsrCaps, AsrOptions, BackendId, SpeechEngine, StreamingSession, Transcript};

/// Offline Parakeet / NeMo Transducer model files required by `sherpa-rs`.
#[derive(Debug, Clone)]
pub struct ParakeetPaths {
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub joiner: PathBuf,
    pub tokens: PathBuf,
}

impl ParakeetPaths {
    pub fn exists(&self) -> bool {
        self.encoder.exists()
            && self.decoder.exists()
            && self.joiner.exists()
            && self.tokens.exists()
    }
}

/// Offline Moonshine model files required by `sherpa-rs`.
#[derive(Debug, Clone)]
pub struct MoonshinePaths {
    pub preprocessor: PathBuf,
    pub encoder: PathBuf,
    pub uncached_decoder: PathBuf,
    pub cached_decoder: PathBuf,
    pub tokens: PathBuf,
}

impl MoonshinePaths {
    pub fn exists(&self) -> bool {
        self.preprocessor.exists()
            && self.encoder.exists()
            && self.uncached_decoder.exists()
            && self.cached_decoder.exists()
            && self.tokens.exists()
    }
}

/// Local Parakeet / transducer backend powered by `sherpa-rs` (`sherpa-onnx`).
pub struct SherpaParakeetEngine {
    id: BackendId,
    paths: ParakeetPaths,
    recognizer: Arc<Mutex<Option<TransducerRecognizer>>>,
}

impl SherpaParakeetEngine {
    pub fn new(id: impl Into<BackendId>, paths: ParakeetPaths) -> Self {
        Self {
            id: id.into(),
            paths,
            recognizer: Arc::new(Mutex::new(None)),
        }
    }

    fn ensure_loaded(&self) -> Result<()> {
        let mut guard = self
            .recognizer
            .lock()
            .map_err(|_| AgamError::Asr("sherpa parakeet lock poisoned".into()))?;
        if guard.is_some() {
            return Ok(());
        }
        if !self.paths.exists() {
            return Err(AgamError::Asr(
                "sherpa-parakeet model files are missing".into(),
            ));
        }
        let cfg = TransducerConfig {
            encoder: self.paths.encoder.to_string_lossy().into_owned(),
            decoder: self.paths.decoder.to_string_lossy().into_owned(),
            joiner: self.paths.joiner.to_string_lossy().into_owned(),
            tokens: self.paths.tokens.to_string_lossy().into_owned(),
            model_type: "nemo_transducer".into(),
            ..Default::default()
        };
        let rec = TransducerRecognizer::new(cfg)
            .map_err(|e| AgamError::Asr(format!("failed to load sherpa parakeet: {e}")))?;
        *guard = Some(rec);
        Ok(())
    }
}

#[async_trait]
impl SpeechEngine for SherpaParakeetEngine {
    fn id(&self) -> BackendId {
        self.id.clone()
    }

    fn capabilities(&self) -> AsrCaps {
        AsrCaps {
            streaming: false,
            local: true,
            gpu_accelerated: false,
            timestamps: false,
            supported_languages: vec![
                "en", "bg", "hr", "cs", "da", "nl", "et", "fi", "fr", "de", "el", "hu", "it", "lv",
                "lt", "mt", "pl", "pt", "ro", "sk", "sl", "es", "sv", "ru", "uk",
            ]
            .into_iter()
            .map(str::to_string)
            .collect(),
        }
    }

    async fn is_available(&self) -> bool {
        self.paths.exists()
    }

    async fn transcribe(
        &self,
        samples: &[f32],
        sample_rate: u32,
        opts: &AsrOptions,
    ) -> Result<Transcript> {
        self.ensure_loaded()?;
        let rec_arc = Arc::clone(&self.recognizer);
        let engine_id = self.id.clone();
        let pcm = samples.to_vec();
        let lang = opts.language.clone();

        tokio::task::spawn_blocking(move || -> Result<Transcript> {
            let started = Instant::now();
            let mut guard = rec_arc
                .lock()
                .map_err(|_| AgamError::Asr("sherpa parakeet lock poisoned".into()))?;
            let rec = guard
                .as_mut()
                .ok_or_else(|| AgamError::Asr("sherpa parakeet not loaded".into()))?;
            let text = rec.transcribe(sample_rate, &pcm);
            let duration_ms = if sample_rate > 0 {
                (pcm.len() as u64 * 1000) / sample_rate as u64
            } else {
                0
            };
            Ok(Transcript {
                text,
                language: lang,
                duration_ms,
                latency_ms: started.elapsed().as_millis() as u64,
                engine: engine_id,
                segments: Vec::new(),
            })
        })
        .await
        .map_err(|e| AgamError::Asr(format!("sherpa parakeet worker panicked: {e}")))?
    }

    async fn start_stream(
        &self,
        _opts: &AsrOptions,
        _partial_tx: mpsc::Sender<String>,
    ) -> Result<Box<dyn StreamingSession>> {
        Err(AgamError::NotSupported(
            "sherpa-parakeet is an offline transducer; use Zipformer streaming or Deepgram for live partials"
                .into(),
        ))
    }

    async fn unload(&self) -> Result<()> {
        let mut guard = self
            .recognizer
            .lock()
            .map_err(|_| AgamError::Asr("sherpa parakeet lock poisoned".into()))?;
        *guard = None;
        Ok(())
    }
}

/// Local Moonshine offline backend powered by `sherpa-rs`.
pub struct SherpaMoonshineEngine {
    id: BackendId,
    paths: MoonshinePaths,
    recognizer: Arc<Mutex<Option<MoonshineRecognizer>>>,
}

impl SherpaMoonshineEngine {
    pub fn new(id: impl Into<BackendId>, paths: MoonshinePaths) -> Self {
        Self {
            id: id.into(),
            paths,
            recognizer: Arc::new(Mutex::new(None)),
        }
    }

    fn ensure_loaded(&self) -> Result<()> {
        let mut guard = self
            .recognizer
            .lock()
            .map_err(|_| AgamError::Asr("sherpa moonshine lock poisoned".into()))?;
        if guard.is_some() {
            return Ok(());
        }
        if !self.paths.exists() {
            return Err(AgamError::Asr(
                "sherpa-moonshine model files are missing".into(),
            ));
        }
        let cfg = MoonshineConfig {
            preprocessor: self.paths.preprocessor.to_string_lossy().into_owned(),
            encoder: self.paths.encoder.to_string_lossy().into_owned(),
            uncached_decoder: self.paths.uncached_decoder.to_string_lossy().into_owned(),
            cached_decoder: self.paths.cached_decoder.to_string_lossy().into_owned(),
            tokens: self.paths.tokens.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let rec = MoonshineRecognizer::new(cfg)
            .map_err(|e| AgamError::Asr(format!("failed to load sherpa moonshine: {e}")))?;
        *guard = Some(rec);
        Ok(())
    }
}

#[async_trait]
impl SpeechEngine for SherpaMoonshineEngine {
    fn id(&self) -> BackendId {
        self.id.clone()
    }

    fn capabilities(&self) -> AsrCaps {
        AsrCaps {
            streaming: false,
            local: true,
            gpu_accelerated: false,
            timestamps: false,
            supported_languages: vec!["en".into()],
        }
    }

    async fn is_available(&self) -> bool {
        self.paths.exists()
    }

    async fn transcribe(
        &self,
        samples: &[f32],
        sample_rate: u32,
        opts: &AsrOptions,
    ) -> Result<Transcript> {
        self.ensure_loaded()?;
        let rec_arc = Arc::clone(&self.recognizer);
        let engine_id = self.id.clone();
        let pcm = samples.to_vec();
        let lang = opts.language.clone().or_else(|| Some("en".into()));

        tokio::task::spawn_blocking(move || -> Result<Transcript> {
            let started = Instant::now();
            let mut guard = rec_arc
                .lock()
                .map_err(|_| AgamError::Asr("sherpa moonshine lock poisoned".into()))?;
            let rec = guard
                .as_mut()
                .ok_or_else(|| AgamError::Asr("sherpa moonshine not loaded".into()))?;
            let result = rec.transcribe(sample_rate, &pcm);
            let duration_ms = if sample_rate > 0 {
                (pcm.len() as u64 * 1000) / sample_rate as u64
            } else {
                0
            };
            Ok(Transcript {
                text: result.text,
                language: lang,
                duration_ms,
                latency_ms: started.elapsed().as_millis() as u64,
                engine: engine_id,
                segments: Vec::new(),
            })
        })
        .await
        .map_err(|e| AgamError::Asr(format!("sherpa moonshine worker panicked: {e}")))?
    }

    async fn start_stream(
        &self,
        _opts: &AsrOptions,
        _partial_tx: mpsc::Sender<String>,
    ) -> Result<Box<dyn StreamingSession>> {
        Err(AgamError::NotSupported(
            "sherpa-moonshine is offline-only".into(),
        ))
    }

    async fn unload(&self) -> Result<()> {
        let mut guard = self
            .recognizer
            .lock()
            .map_err(|_| AgamError::Asr("sherpa moonshine lock poisoned".into()))?;
        *guard = None;
        Ok(())
    }
}
