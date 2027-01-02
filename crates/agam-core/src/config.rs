use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{AgamError, Result};

/// High-level category of the active foreground application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AppCategory {
    Ide,
    Email,
    Chat,
    Browser,
    Docs,
    Terminal,
    Meeting,
    #[default]
    Other,
}

/// Retention policy for stored history, audio, and meeting records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", content = "days", rename_all = "snake_case")]
pub enum RetentionPolicy {
    Forever,
    Days(u32),
    Never,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        Self::Days(30)
    }
}

impl RetentionPolicy {
    pub fn should_persist(self) -> bool {
        !matches!(self, Self::Never)
    }

    pub fn max_age_days(self) -> Option<u32> {
        match self {
            Self::Days(d) => Some(d),
            Self::Forever | Self::Never => None,
        }
    }
}

/// Cloud ASR backend configuration (secrets live in OS keychain, not in this file).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CloudAsrConfig {
    pub enabled: bool,
    pub provider: String,
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub language: Option<String>,
    pub streaming: bool,
}

fn default_true() -> bool {
    true
}

/// Automatic Speech Recognition configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AsrConfig {
    pub default: String,
    pub fallback: String,
    pub language: Option<String>,
    pub per_app: BTreeMap<String, String>,
    pub idle_unload_secs: u64,
    /// Optional worker thread count override for local engines (`None` = auto physical cores).
    pub threads: Option<usize>,
    /// Optional beam width override for full-context second-pass decoding (`None` = engine default).
    pub beam_size: Option<usize>,
    /// Enable low-CPU live streaming cadence on battery-constrained laptops.
    pub low_cpu: bool,
    /// Emit real-time streaming partial transcripts while speaking (when engine supports streaming).
    #[serde(default = "default_true")]
    pub streaming_partials: bool,
    pub cloud: CloudAsrConfig,
}

impl Default for AsrConfig {
    fn default() -> Self {
        Self {
            default: "tinyasr-en".to_string(),
            fallback: "whisper-base".to_string(),
            language: None,
            per_app: BTreeMap::new(),
            idle_unload_secs: 300,
            threads: None,
            beam_size: None,
            low_cpu: false,
            streaming_partials: true,
            cloud: CloudAsrConfig::default(),
        }
    }
}

impl AsrConfig {
    /// Resolve the preferred ASR backend ID for the given app name (case-insensitive fallback).
    pub fn backend_for_app(&self, app_name: &str) -> &str {
        if let Some(id) = self.per_app.get(app_name) {
            return id.as_str();
        }
        let lower = app_name.to_ascii_lowercase();
        for (k, v) in &self.per_app {
            if k.to_ascii_lowercase() == lower {
                return v.as_str();
            }
        }
        self.default.as_str()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OllamaConfig {
    pub base_url: String,
    pub model: String,
}

impl Default for OllamaConfig {
    fn default() -> Self {
        Self {
            base_url: "http://127.0.0.1:11434".to_string(),
            model: "qwen3:4b-instruct-q4_K_M".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenAiCompatConfig {
    pub base_url: String,
    pub model: String,
}

impl Default for OpenAiCompatConfig {
    fn default() -> Self {
        Self {
            base_url: "https://api.openai.com/v1".to_string(),
            model: "gpt-4o-mini".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeminiConfig {
    pub model: String,
}

impl Default for GeminiConfig {
    fn default() -> Self {
        Self {
            model: "gemini-2.5-flash".to_string(),
        }
    }
}

/// Text refinement / LLM backend configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmConfig {
    pub default: String,
    pub timeout_ms: u64,
    pub ollama: OllamaConfig,
    pub openai_compat: OpenAiCompatConfig,
    pub gemini: GeminiConfig,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            default: "rules".to_string(),
            timeout_ms: 2500,
            ollama: OllamaConfig::default(),
            openai_compat: OpenAiCompatConfig::default(),
            gemini: GeminiConfig::default(),
        }
    }
}

/// Global hotkey bindings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyConfig {
    pub push_to_talk: String,
    pub hands_free: String,
    pub polish: String,
    pub scratchpad: String,
    pub cancel: String,
    pub hold_threshold_ms: u64,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            push_to_talk: "Ctrl+Super".to_string(),
            hands_free: "Ctrl+Super double-tap".to_string(),
            polish: "Ctrl+Shift+Super".to_string(),
            scratchpad: "Alt+Super+N".to_string(),
            cancel: "Escape".to_string(),
            hold_threshold_ms: 150,
        }
    }
}

/// Audio capture and VAD configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    pub device: Option<String>,
    pub pre_roll_ms: u32,
    pub vad_silence_ms: u32,
    pub sample_rate: u32,
    pub sound_cues: bool,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            device: None,
            pre_roll_ms: 300,
            vad_silence_ms: 1200,
            sample_rate: 16_000,
            sound_cues: true,
        }
    }
}

/// Persisted status for a single onboarding step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OnboardingStepStatus {
    #[default]
    Pending,
    Done,
    Skipped,
}

fn default_onboarding_step() -> u8 {
    1
}

/// Root Agam configuration persisted as TOML.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub asr: AsrConfig,
    pub llm: LlmConfig,
    pub hotkeys: HotkeyConfig,
    pub audio: AudioConfig,
    pub retention: RetentionPolicy,
    pub launch_at_login: bool,
    pub telemetry_enabled: bool,
    /// Optional user display name used for calm Home greeting (`"Good evening, {name}."`).
    pub user_name: Option<String>,
    /// Whether the user has completed or dismissed first-run onboarding.
    pub onboarding_completed: bool,
    /// Persist Light/Dark appearance choice across restarts.
    pub dark_mode: bool,
    /// Current onboarding step to resume at (1..=7).
    #[serde(default = "default_onboarding_step")]
    pub onboarding_step: u8,
    /// Persisted per-step onboarding status keyed by step number (`"1"`..=`"7"`).
    #[serde(default)]
    pub onboarding_steps: BTreeMap<String, OnboardingStepStatus>,
    /// Whether the user skipped onboarding setup (shows Home resume banner until completed).
    #[serde(default)]
    pub onboarding_skipped: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            asr: AsrConfig::default(),
            llm: LlmConfig::default(),
            hotkeys: HotkeyConfig::default(),
            audio: AudioConfig::default(),
            retention: RetentionPolicy::default(),
            launch_at_login: false,
            telemetry_enabled: false,
            user_name: None,
            onboarding_completed: false,
            dark_mode: false,
            onboarding_step: 1,
            onboarding_steps: BTreeMap::new(),
            onboarding_skipped: false,
        }
    }
}

impl Config {
    /// Validate configuration invariants and return a descriptive error on invalid values.
    pub fn validate(&self) -> Result<()> {
        if self.asr.default.trim().is_empty() {
            return Err(AgamError::Config("asr.default must not be empty".into()));
        }
        if self.asr.fallback.trim().is_empty() {
            return Err(AgamError::Config("asr.fallback must not be empty".into()));
        }
        if self.llm.default.trim().is_empty() {
            return Err(AgamError::Config("llm.default must not be empty".into()));
        }
        if self.llm.timeout_ms == 0 {
            return Err(AgamError::Config("llm.timeout_ms must be > 0".into()));
        }
        if self.audio.sample_rate < 8_000 || self.audio.sample_rate > 192_000 {
            return Err(AgamError::Config(format!(
                "audio.sample_rate {} out of supported range [8000, 192000]",
                self.audio.sample_rate
            )));
        }
        if self.audio.pre_roll_ms > 5_000 {
            return Err(AgamError::Config(
                "audio.pre_roll_ms must be <= 5000".into(),
            ));
        }
        if self.audio.vad_silence_ms < 100 || self.audio.vad_silence_ms > 30_000 {
            return Err(AgamError::Config(
                "audio.vad_silence_ms must be within [100, 30000]".into(),
            ));
        }
        if self.hotkeys.push_to_talk.trim().is_empty() {
            return Err(AgamError::Config(
                "hotkeys.push_to_talk must not be empty".into(),
            ));
        }
        if self.hotkeys.cancel.trim().is_empty() {
            return Err(AgamError::Config("hotkeys.cancel must not be empty".into()));
        }
        if matches!(self.retention, RetentionPolicy::Days(0)) {
            return Err(AgamError::Config(
                "retention.days must be >= 1; use mode = \"never\" to disable storage".into(),
            ));
        }
        Ok(())
    }

    /// Load configuration from a TOML file. If the file does not exist, returns defaults.
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            let cfg = Self::default();
            cfg.validate()?;
            return Ok(cfg);
        }
        let raw = fs::read_to_string(path)?;
        let cfg: Self = toml::from_str(&raw)?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Validate and atomically write configuration to a TOML file.
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let encoded = toml::to_string_pretty(self)?;
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, encoded)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_valid_and_matches_spec() {
        let cfg = Config::default();
        cfg.validate().expect("default config should validate");
        assert_eq!(cfg.asr.default, "tinyasr-en");
        assert_eq!(cfg.asr.fallback, "whisper-base");
        assert_eq!(cfg.llm.default, "rules");
        assert_eq!(cfg.llm.timeout_ms, 2500);
        assert_eq!(cfg.llm.ollama.model, "qwen3:4b-instruct-q4_K_M");
        assert_eq!(cfg.hotkeys.push_to_talk, "Ctrl+Super");
        assert_eq!(cfg.hotkeys.hands_free, "Ctrl+Super double-tap");
        assert_eq!(cfg.hotkeys.polish, "Ctrl+Shift+Super");
        assert_eq!(cfg.hotkeys.scratchpad, "Alt+Super+N");
        assert_eq!(cfg.hotkeys.cancel, "Escape");
        assert_eq!(cfg.hotkeys.hold_threshold_ms, 150);
        assert_eq!(cfg.audio.pre_roll_ms, 300);
        assert_eq!(cfg.audio.vad_silence_ms, 1200);
        assert_eq!(cfg.audio.sample_rate, 16_000);
        assert!(cfg.audio.sound_cues);
        assert_eq!(cfg.retention, RetentionPolicy::Days(30));
        assert_eq!(cfg.user_name, None);
        assert!(!cfg.onboarding_completed);
        assert_eq!(cfg.onboarding_step, 1);
        assert!(cfg.onboarding_steps.is_empty());
        assert!(!cfg.onboarding_skipped);
    }

    #[test]
    fn config_backwards_compat_and_profile_fields() {
        let legacy_toml = r#"
launch_at_login = false
"#;
        let loaded: Config = toml::from_str(legacy_toml).expect("legacy config parses");
        assert_eq!(loaded.user_name, None);
        assert!(!loaded.onboarding_completed);
        assert!(!loaded.dark_mode);
        assert_eq!(loaded.onboarding_step, 1);
        assert!(loaded.onboarding_steps.is_empty());
        assert!(!loaded.onboarding_skipped);

        let mut steps = BTreeMap::new();
        steps.insert("1".to_string(), OnboardingStepStatus::Done);
        steps.insert("2".to_string(), OnboardingStepStatus::Pending);
        steps.insert("6".to_string(), OnboardingStepStatus::Skipped);

        let mut cfg = Config {
            user_name: Some("Asha".to_string()),
            onboarding_completed: true,
            dark_mode: true,
            onboarding_step: 4,
            onboarding_steps: steps,
            onboarding_skipped: true,
            ..Default::default()
        };
        let encoded = toml::to_string_pretty(&cfg).expect("serialize");
        let roundtrip: Config = toml::from_str(&encoded).expect("deserialize");
        assert_eq!(roundtrip.user_name.as_deref(), Some("Asha"));
        assert!(roundtrip.onboarding_completed);
        assert!(roundtrip.dark_mode);
        assert_eq!(roundtrip.onboarding_step, 4);
        assert_eq!(
            roundtrip.onboarding_steps.get("1"),
            Some(&OnboardingStepStatus::Done)
        );
        assert_eq!(
            roundtrip.onboarding_steps.get("2"),
            Some(&OnboardingStepStatus::Pending)
        );
        assert_eq!(
            roundtrip.onboarding_steps.get("6"),
            Some(&OnboardingStepStatus::Skipped)
        );
        assert!(roundtrip.onboarding_skipped);
        cfg.user_name = None;
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn config_toml_roundtrip() {
        let mut cfg = Config::default();
        cfg.asr
            .per_app
            .insert("Code".to_string(), "whisper-turbo".to_string());
        cfg.audio.device = Some("USB Mic".to_string());
        cfg.retention = RetentionPolicy::Forever;
        cfg.launch_at_login = true;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        cfg.save(&path).expect("save config");

        let loaded = Config::load(&path).expect("load config");
        assert_eq!(cfg, loaded);
        assert_eq!(loaded.asr.backend_for_app("code"), "whisper-turbo");
        assert_eq!(loaded.asr.backend_for_app("Slack"), "tinyasr-en");
    }

    #[test]
    fn load_missing_file_returns_defaults() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("does-not-exist.toml");
        let cfg = Config::load(&path).expect("missing file should yield defaults");
        assert_eq!(cfg, Config::default());
    }

    #[test]
    fn retention_policy_helpers_and_validation() {
        assert!(RetentionPolicy::Forever.should_persist());
        assert_eq!(RetentionPolicy::Forever.max_age_days(), None);
        assert!(RetentionPolicy::Days(14).should_persist());
        assert_eq!(RetentionPolicy::Days(14).max_age_days(), Some(14));
        assert!(!RetentionPolicy::Never.should_persist());
        assert_eq!(RetentionPolicy::Never.max_age_days(), None);

        let bad = Config {
            retention: RetentionPolicy::Days(0),
            ..Default::default()
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn invalid_audio_and_llm_configs_rejected() {
        let mut cfg = Config::default();
        cfg.audio.sample_rate = 100;
        assert!(cfg.validate().is_err());

        let mut cfg = Config::default();
        cfg.llm.timeout_ms = 0;
        assert!(cfg.validate().is_err());
    }
}
