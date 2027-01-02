use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agam_asr::{
    AsrCaps, AsrOptions, BackendId, BackendRegistry, SpeechEngine, StreamingSession, Transcript,
};
use agam_audio::{
    AudioCapture, CpalCapture, EnergyZcrVad, LoopbackCapture, SystemLoopbackCapture, Vad,
};
use agam_core::{AgamError, AppPaths, Config, Result};
use agam_llm::RefinerRegistry;
use agam_platform::Platform;
use agam_store::Store;
use agam_text::{DefaultTextProcessor, TextProcessor};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::EngineHandle;
use crate::actor::{AgamEngine, spawn_engine_actor};

/// Metadata describing an ASR or LLM engine option for UI/CLI discovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineDescriptor {
    pub id: String,
    pub display_name: String,
    pub local: bool,
    pub description: String,
}

/// Built-in catalog of supported ASR engine IDs (not all may be locally installed yet).
pub fn available_asr_engines() -> Vec<EngineDescriptor> {
    vec![
        EngineDescriptor {
            id: "tinyasr-en".into(),
            display_name: "TinyASR English / RU / UK (INT4)".into(),
            local: true,
            description: "Ultra-lightweight streaming INT4 Zipformer with full-context second pass"
                .into(),
        },
        EngineDescriptor {
            id: "tinyasr-ta".into(),
            display_name: "TinyASR Tamil / TE / KN / ML (INT4)".into(),
            local: true,
            description: "Streaming INT4 Zipformer pack for Tamil, Telugu, Kannada, and Malayalam"
                .into(),
        },
        EngineDescriptor {
            id: "tinyasr-hi".into(),
            display_name: "TinyASR Hindi / MR / UR (INT4)".into(),
            local: true,
            description: "Streaming INT4 Zipformer pack for Hindi, Marathi, and Urdu".into(),
        },
        EngineDescriptor {
            id: "tinyasr-indic".into(),
            display_name: "TinyASR Indic GU / PA / SI / OR / AS (INT4)".into(),
            local: true,
            description:
                "Streaming INT4 Zipformer pack for Gujarati, Punjabi, Sinhala, Odia, Assamese"
                    .into(),
        },
        EngineDescriptor {
            id: "tinyasr-eu-west".into(),
            display_name: "TinyASR ES / IT / PT (INT4)".into(),
            local: true,
            description: "Streaming INT4 Zipformer pack for Spanish, Italian, and Portuguese"
                .into(),
        },
        EngineDescriptor {
            id: "tinyasr-fr-de".into(),
            display_name: "TinyASR FR / DE (INT4)".into(),
            local: true,
            description: "Streaming INT4 Zipformer pack for French and German".into(),
        },
        EngineDescriptor {
            id: "sherpa-parakeet".into(),
            display_name: "Parakeet TDT 0.6B v3 (int8)".into(),
            local: true,
            description: "Fast multilingual local ONNX ASR via sherpa-onnx".into(),
        },
        EngineDescriptor {
            id: "sherpa-moonshine-base".into(),
            display_name: "Moonshine Base EN (int8)".into(),
            local: true,
            description: "Lightweight local English ONNX ASR via sherpa-onnx".into(),
        },
        EngineDescriptor {
            id: "whisper-turbo".into(),
            display_name: "Whisper Large v3 Turbo (Q5_0)".into(),
            local: true,
            description: "High-accuracy multilingual local Whisper via whisper.cpp".into(),
        },
        EngineDescriptor {
            id: "whisper-small".into(),
            display_name: "Whisper Small".into(),
            local: true,
            description: "Balanced local multilingual Whisper model".into(),
        },
        EngineDescriptor {
            id: "whisper-tiny-en".into(),
            display_name: "Whisper Tiny EN (FP16)".into(),
            local: true,
            description: "Fastest compact English-only local Whisper model".into(),
        },
        EngineDescriptor {
            id: "whisper-tiny".into(),
            display_name: "Whisper Tiny (FP16)".into(),
            local: true,
            description: "Compact multilingual local Whisper model".into(),
        },
        EngineDescriptor {
            id: "whisper-base-en".into(),
            display_name: "Whisper Base EN (FP16)".into(),
            local: true,
            description: "Balanced fast English-only local Whisper model".into(),
        },
        EngineDescriptor {
            id: "whisper-base".into(),
            display_name: "Whisper Base".into(),
            local: true,
            description: "Compact local multilingual Whisper model".into(),
        },
        EngineDescriptor {
            id: "cloud-openai".into(),
            display_name: "OpenAI-compatible Cloud ASR".into(),
            local: false,
            description: "Remote Whisper-compatible /v1/audio/transcriptions endpoint".into(),
        },
        EngineDescriptor {
            id: "cloud-deepgram".into(),
            display_name: "Deepgram Streaming ASR".into(),
            local: false,
            description: "Low-latency remote WebSocket streaming transcription".into(),
        },
    ]
}

/// Built-in catalog of supported LLM / text-refinement engine IDs.
pub fn available_llm_engines() -> Vec<EngineDescriptor> {
    vec![
        EngineDescriptor {
            id: "rules".into(),
            display_name: "Rules (built-in)".into(),
            local: true,
            description: "Fast deterministic zero-network cleanup fallback".into(),
        },
        EngineDescriptor {
            id: "off".into(),
            display_name: "Off".into(),
            local: true,
            description: "Disable refinement pass completely".into(),
        },
        EngineDescriptor {
            id: "ollama".into(),
            display_name: "Ollama (local)".into(),
            local: true,
            description: "Local HTTP chat completions via Ollama".into(),
        },
        EngineDescriptor {
            id: "openai_compat".into(),
            display_name: "OpenAI-compatible API".into(),
            local: false,
            description: "Remote or local /v1/chat/completions endpoint".into(),
        },
        EngineDescriptor {
            id: "gemini".into(),
            display_name: "Google Gemini".into(),
            local: false,
            description: "Google Gemini generateContent REST API".into(),
        },
    ]
}

/// Runtime tuning options for [`AgamEngine`].
#[derive(Debug, Clone)]
pub struct EngineOptions {
    /// Capacity of the internal command channel.
    pub command_channel_capacity: usize,
    /// Capacity of the broadcast event channel.
    pub event_channel_capacity: usize,
    /// Minimum delay between emitted `AgamEvent::AudioLevel` events.
    pub level_emit_interval: Duration,
    /// Delay before checking the target textbox for post-insert manual edits (`None` disables).
    pub post_insert_check_delay: Option<Duration>,
    /// Interval for background maintenance (retention pruning & idle model unload).
    pub maintenance_interval: Duration,
    /// Interval for polling `MicActivityMonitor` to detect active meetings.
    pub meeting_poll_interval: Duration,
    /// Per-app cooldown window for `AgamEvent::MeetingDetected`.
    pub meeting_cooldown: Duration,
    /// Directory where chunked meeting recordings are stored.
    pub meetings_dir: PathBuf,
    /// Optional delay before returning from `Saved` / `Cancelled` / `Error` to `Idle`.
    pub transient_state_hold: Duration,
}

impl Default for EngineOptions {
    fn default() -> Self {
        let meetings_dir = AppPaths::discover()
            .map(|p| p.data_dir.join("meetings"))
            .unwrap_or_else(|_| std::env::temp_dir().join("agam").join("meetings"));
        Self {
            command_channel_capacity: 128,
            event_channel_capacity: 256,
            level_emit_interval: Duration::from_millis(33), // ~30 Hz
            post_insert_check_delay: None,
            maintenance_interval: Duration::from_secs(60),
            meeting_poll_interval: Duration::from_secs(10),
            meeting_cooldown: Duration::from_secs(15 * 60),
            meetings_dir,
            transient_state_hold: Duration::ZERO,
        }
    }
}

/// Placeholder ASR engine returned when no real local/cloud ASR model is loaded yet.
/// Reports `is_available() == false` so fallback chains and UI status behave honestly.
pub struct UnavailableSpeechEngine {
    id: BackendId,
    reason: String,
}

impl UnavailableSpeechEngine {
    pub fn new(id: impl Into<BackendId>, reason: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            reason: reason.into(),
        }
    }
}

#[async_trait]
impl SpeechEngine for UnavailableSpeechEngine {
    fn id(&self) -> BackendId {
        self.id.clone()
    }

    fn capabilities(&self) -> AsrCaps {
        AsrCaps {
            streaming: false,
            local: true,
            gpu_accelerated: false,
            timestamps: false,
            supported_languages: vec!["mul".into()],
        }
    }

    async fn is_available(&self) -> bool {
        false
    }

    async fn transcribe(
        &self,
        _samples: &[f32],
        _sample_rate: u32,
        _opts: &AsrOptions,
    ) -> Result<Transcript> {
        Err(AgamError::Asr(format!(
            "ASR backend '{}' is unavailable: {}",
            self.id, self.reason
        )))
    }

    async fn start_stream(
        &self,
        _opts: &AsrOptions,
        _partial_tx: mpsc::Sender<String>,
    ) -> Result<Box<dyn StreamingSession>> {
        Err(AgamError::Asr(format!(
            "ASR backend '{}' is unavailable: {}",
            self.id, self.reason
        )))
    }
}

/// TinyASR INT4 model IDs, filenames, default language, and advertised language codes.
const TINYASR_MODEL_PACKS: &[(&str, &str, &str, &[&str])] = &[
    ("tinyasr-en", "en-ru-uk.tzf", "en", &["en", "ru", "uk"]),
    (
        "tinyasr-ta",
        "ta-te-kn-ml.tzf",
        "ta",
        &["ta", "te", "kn", "ml"],
    ),
    (
        "tinyasr-hi",
        "hi-mr-ur.tzf",
        "hi",
        &["hi", "hi-Deva", "mr", "mr-Deva", "ur"],
    ),
    (
        "tinyasr-indic",
        "gu-bn-pa-si-or-as.tzf",
        "gu",
        &["gu", "pa", "si", "or", "as"],
    ),
    (
        "tinyasr-eu-west",
        "en-es-it-pt.tzf",
        "es",
        &["es", "it", "pt"],
    ),
    ("tinyasr-fr-de", "fr-de.tzf", "fr", &["fr", "de"]),
];

/// Whisper model IDs and filenames matching `crates/agam-models/src/catalog.toml`.
const WHISPER_MODEL_FILES: &[(&str, &str)] = &[
    ("whisper-tiny-en", "ggml-tiny.en.bin"),
    ("whisper-tiny", "ggml-tiny.bin"),
    ("whisper-base-en", "ggml-base.en.bin"),
    ("whisper-base", "ggml-base.bin"),
    ("whisper-small", "ggml-small.bin"),
    ("whisper-turbo", "ggml-large-v3-turbo-q5_0.bin"),
];

/// Build a default [`BackendRegistry`] populated with local TinyASR (when compiled with
/// `asr-tinyasr`), Whisper (when compiled with `asr-whisper`), cloud engines (when enabled),
/// and honest placeholders for unavailable IDs.
pub fn default_asr_registry(
    config: &Config,
    platform: Option<Arc<dyn Platform>>,
) -> Arc<BackendRegistry> {
    let models_dir = AppPaths::discover()
        .map(|p| p.models_dir)
        .unwrap_or_else(|_| PathBuf::from("models"));
    default_asr_registry_with_models_dir(config, &models_dir, platform)
}

/// Build a default [`BackendRegistry`] resolving local TinyASR and Whisper models relative to `models_dir`.
pub fn default_asr_registry_with_models_dir(
    config: &Config,
    models_dir: &Path,
    platform: Option<Arc<dyn Platform>>,
) -> Arc<BackendRegistry> {
    let primary = Arc::new(UnavailableSpeechEngine::new(
        config.asr.default.clone(),
        "no speech model installed — download a speech model in Settings -> Models to start dictating",
    )) as Arc<dyn SpeechEngine>;

    let reg = BackendRegistry::new(primary);

    if config.asr.fallback != config.asr.default {
        reg.register(Arc::new(UnavailableSpeechEngine::new(
            config.asr.fallback.clone(),
            "no fallback speech model installed — download a speech model in Settings -> Models to start dictating",
        )));
        let _ = reg.set_fallback(&BackendId::from(config.asr.fallback.as_str()));
    }

    let silero_vad_path = models_dir.join("silero-vad-v5").join("silero_vad.onnx");
    let para_path = {
        let p = models_dir.join("tinyasr-par").join("tinypar.tpar");
        p.is_file().then_some(p)
    };
    let lid_path = {
        let p = models_dir.join("tinyasr-lid").join("tinylid.bin");
        p.is_file().then_some(p)
    };

    for &(id, filename, default_lang, langs) in TINYASR_MODEL_PACKS {
        let tzf_path = models_dir.join(id).join(filename);
        let supported: Vec<String> = langs.iter().map(|s| (*s).to_string()).collect();
        if let Some(engine) = agam_asr::try_tinyasr_engine(
            id,
            tzf_path,
            silero_vad_path.clone(),
            para_path.clone(),
            lid_path.clone(),
            default_lang,
            supported,
            config.asr.threads,
            config.asr.beam_size,
            config.asr.low_cpu,
        ) {
            reg.register(engine);
        }
    }

    for &(id, filename) in WHISPER_MODEL_FILES {
        let model_path = models_dir.join(id).join(filename);
        if let Some(engine) = agam_asr::try_whisper_engine(id, model_path, false) {
            reg.register(engine);
        }
    }

    if config.asr.cloud.enabled
        && let Some(plat) = platform
    {
        let provider_name = config.asr.cloud.provider.trim().to_ascii_lowercase();
        let base_url = config
            .asr
            .cloud
            .base_url
            .clone()
            .unwrap_or_else(|| "https://api.openai.com/v1".to_string());
        let model = config
            .asr
            .cloud
            .model
            .clone()
            .unwrap_or_else(|| "whisper-1".to_string());
        let key_cb: agam_asr::ApiKeyProvider = {
            let plat = Arc::clone(&plat);
            let account = if provider_name.is_empty() {
                "cloud_asr_api_key".to_string()
            } else {
                format!("{provider_name}_api_key")
            };
            Arc::new(move || {
                std::env::var("AGAM_CLOUD_ASR_API_KEY")
                    .ok()
                    .or_else(|| std::env::var("OPENAI_API_KEY").ok())
                    .or_else(|| plat.keychain().get_secret(&account).ok().flatten())
            })
        };

        if let Ok(cloud) =
            agam_asr::OpenAiCompatCloudEngine::new("cloud-openai", base_url, model, key_cb)
        {
            reg.register(Arc::new(cloud));
        }
    }

    Arc::new(reg)
}

/// Build a default [`RefinerRegistry`] wired to `config.llm` and optional platform keychain.
pub fn default_llm_registry(
    config: &Config,
    platform: Option<Arc<dyn Platform>>,
) -> Arc<RefinerRegistry> {
    let key_provider: Option<agam_llm::ApiKeyProvider> = platform.map(|plat| {
        Arc::new(move |account: &str| plat.keychain().get_secret(account).ok().flatten())
            as agam_llm::ApiKeyProvider
    });
    Arc::new(RefinerRegistry::from_config(&config.llm, key_provider))
}

/// Builder for constructing and spawning an [`AgamEngine`] actor.
pub struct EngineBuilder {
    config: Config,
    platform: Arc<dyn Platform>,
    store: Store,
    asr_registry: Option<Arc<BackendRegistry>>,
    llm_registry: Option<Arc<RefinerRegistry>>,
    audio_capture: Option<Arc<dyn AudioCapture>>,
    loopback_capture: Option<Arc<dyn LoopbackCapture>>,
    vad_factory: Option<Arc<dyn Fn() -> Box<dyn Vad> + Send + Sync>>,
    text_processor: Option<Arc<dyn TextProcessor>>,
    options: EngineOptions,
}

impl EngineBuilder {
    pub fn new(config: Config, platform: Arc<dyn Platform>, store: Store) -> Self {
        Self {
            config,
            platform,
            store,
            asr_registry: None,
            llm_registry: None,
            audio_capture: None,
            loopback_capture: None,
            vad_factory: None,
            text_processor: None,
            options: EngineOptions::default(),
        }
    }

    pub fn asr_registry(mut self, registry: Arc<BackendRegistry>) -> Self {
        self.asr_registry = Some(registry);
        self
    }

    pub fn llm_registry(mut self, registry: Arc<RefinerRegistry>) -> Self {
        self.llm_registry = Some(registry);
        self
    }

    pub fn audio_capture(mut self, capture: Arc<dyn AudioCapture>) -> Self {
        self.audio_capture = Some(capture);
        self
    }

    pub fn loopback_capture(mut self, loopback: Arc<dyn LoopbackCapture>) -> Self {
        self.loopback_capture = Some(loopback);
        self
    }

    pub fn vad_factory<F>(mut self, factory: F) -> Self
    where
        F: Fn() -> Box<dyn Vad> + Send + Sync + 'static,
    {
        self.vad_factory = Some(Arc::new(factory));
        self
    }

    pub fn text_processor(mut self, processor: Arc<dyn TextProcessor>) -> Self {
        self.text_processor = Some(processor);
        self
    }

    pub fn options(mut self, options: EngineOptions) -> Self {
        self.options = options;
        self
    }

    pub fn post_insert_check_delay(mut self, delay: Option<Duration>) -> Self {
        self.options.post_insert_check_delay = delay;
        self
    }

    pub fn meetings_dir(mut self, dir: PathBuf) -> Self {
        self.options.meetings_dir = dir;
        self
    }

    pub fn build(self) -> AgamEngine {
        let asr_registry = self.asr_registry.unwrap_or_else(|| {
            default_asr_registry(&self.config, Some(Arc::clone(&self.platform)))
        });
        let llm_registry = self.llm_registry.unwrap_or_else(|| {
            default_llm_registry(&self.config, Some(Arc::clone(&self.platform)))
        });
        let audio_capture = self
            .audio_capture
            .unwrap_or_else(|| Arc::new(CpalCapture::new()));
        let loopback_capture = self
            .loopback_capture
            .unwrap_or_else(|| Arc::new(SystemLoopbackCapture::new()));
        let vad_factory = self
            .vad_factory
            .unwrap_or_else(|| Arc::new(|| Box::new(EnergyZcrVad::default())));
        let text_processor = self
            .text_processor
            .unwrap_or_else(|| Arc::new(DefaultTextProcessor::default()));

        AgamEngine::new(
            self.config,
            self.platform,
            self.store,
            asr_registry,
            llm_registry,
            audio_capture,
            loopback_capture,
            vad_factory,
            text_processor,
            self.options,
        )
    }

    /// Spawn the engine actor on the current Tokio runtime and return its [`EngineHandle`].
    pub fn spawn(self) -> (EngineHandle, tokio::task::JoinHandle<()>) {
        spawn_engine_actor(self.build())
    }
}

/// Convenience helper to spawn an engine with default audio/text/meeting components.
pub fn spawn_engine(
    config: Config,
    platform: Arc<dyn Platform>,
    store: Store,
) -> (EngineHandle, tokio::task::JoinHandle<()>) {
    EngineBuilder::new(config, platform, store).spawn()
}
