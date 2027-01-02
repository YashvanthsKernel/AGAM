//! Pure-Rust view-model formatters and state-mapping helpers.

use std::collections::{HashMap, HashSet};

use agam_core::{DictationState, RetentionPolicy};
use agam_models::{ModelCatalog, ModelKind, ModelSpec, ModelStatus};
use agam_platform::PermissionStatus;
use chrono::{DateTime, Local, Timelike, Utc};

use crate::icons::TrayVisualState;

/// Temporary compatibility slice for `UiConfig::default()` until `lib.rs` switches to
/// [`default_asr_backends`]. Callers should prefer deriving backend IDs from [`ModelCatalog`].
pub const DEFAULT_ASR_BACKENDS: &[&str] = &[];

/// Cloud ASR backend IDs surfaced alongside local catalog models.
pub const CLOUD_ASR_BACKENDS: &[&str] = &["cloud-openai", "cloud-deepgram"];

/// Default selectable LLM refiner backend IDs surfaced in Settings and the system tray submenu.
pub const DEFAULT_LLM_BACKENDS: &[&str] = &["rules", "off", "ollama", "openai_compat", "gemini"];

/// One-click push-to-talk presets surfaced in Settings and Onboarding.
/// Order matches [`preset_to_binding`] and [`binding_to_preset_index`].
pub const SHORTCUT_PRESETS: &[&str] = &["Ctrl + Win", "Hold Caps Lock", "Hold Alt", "Custom"];

/// Normalized engine family used for badges and descriptor-driven UI behavior.
///
/// Mirrors the confirmed TinyASR contract in `docs/redesign/ASR_UI_CONTRACT.md`:
/// `"tinyasr" | "whisper" | "sherpa" | "cloud" | "vad" | "lid" | "punctuation" | "diarization"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EngineKind {
    TinyAsr,
    Whisper,
    Sherpa,
    Cloud,
    Vad,
    Lid,
    Punctuation,
    Diarization,
    Llm,
    Other,
}

impl EngineKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "tinyasr" => Some(Self::TinyAsr),
            "whisper" => Some(Self::Whisper),
            "sherpa" => Some(Self::Sherpa),
            "cloud" => Some(Self::Cloud),
            "vad" => Some(Self::Vad),
            "lid" => Some(Self::Lid),
            "punctuation" | "punct" => Some(Self::Punctuation),
            "diarization" | "diar" => Some(Self::Diarization),
            "llm" => Some(Self::Llm),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::TinyAsr => "tinyasr",
            Self::Whisper => "whisper",
            Self::Sherpa => "sherpa",
            Self::Cloud => "cloud",
            Self::Vad => "vad",
            Self::Lid => "lid",
            Self::Punctuation => "punctuation",
            Self::Diarization => "diarization",
            Self::Llm => "llm",
            Self::Other => "other",
        }
    }

    pub fn badge_label(self) -> &'static str {
        match self {
            Self::TinyAsr => "TinyASR",
            Self::Whisper => "Whisper",
            Self::Sherpa => "Sherpa",
            Self::Cloud => "Cloud",
            Self::Vad => "VAD",
            Self::Lid => "LID",
            Self::Punctuation => "Punct",
            Self::Diarization => "Diar",
            Self::Llm => "LLM",
            Self::Other => "Model",
        }
    }
}

/// UI lifecycle state for a model row (per `ASR_UI_CONTRACT.md` §1.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelUiState {
    Available,
    Downloading,
    Verifying,
    Installed,
    Active,
    Failed,
}

impl ModelUiState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Downloading => "downloading",
            Self::Verifying => "verifying",
            Self::Installed => "installed",
            Self::Active => "active",
            Self::Failed => "failed",
        }
    }
}

/// Download phase reported by `agam_models::DownloadProgress` once TinyASR merges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiDownloadPhase {
    #[default]
    Downloading,
    Verifying,
    Unpacking,
}

impl UiDownloadPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Downloading => "Downloading",
            Self::Verifying => "Verifying…",
            Self::Unpacking => "Unpacking…",
        }
    }
}

/// Clean adapter seam for the additive `ModelSpec` fields confirmed in `ASR_UI_CONTRACT.md` (#15).
///
/// On clean `main`, these fields are populated with empty/default values and inferred from the
/// descriptor's `kind` / `id` prefix. Once `feat/tinyasr-integration` merges into `agam-models`,
/// populate this struct directly from `spec.{engine_kind, streaming, compression, requires,
/// archive_size_bytes}` with zero changes to downstream view-model or Slint code.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelDescriptorExtras {
    pub engine_kind: Option<String>,
    pub streaming: Option<bool>,
    pub compression: Option<String>,
    pub requires: Vec<String>,
    pub archive_size_bytes: u64,
    pub speed_label: Option<String>,
    pub accuracy_label: Option<String>,
}

/// Descriptor-driven view model for a single row in Settings → Models.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelDescriptorView {
    pub id: String,
    pub display_name: String,
    pub kind: ModelKind,
    pub kind_label: &'static str,
    pub engine_kind: EngineKind,
    pub engine_badge: &'static str,
    pub languages: Vec<String>,
    pub language_group: &'static str,
    pub languages_label: String,
    pub show_group_header: bool,
    pub download_size_bytes: u64,
    pub size_label: String,
    pub disk_size_label: String,
    pub streaming: bool,
    pub speed_label: String,
    pub accuracy_label: String,
    pub requires_label: String,
    pub recommended: bool,
    pub experimental: bool,
    pub state: ModelUiState,
    pub status_label: String,
    pub error_message: String,
    pub progress: f32,
    pub can_activate: bool,
    pub can_delete: bool,
}

/// Build the default list of ASR backend IDs directly from the embedded [`ModelCatalog`]
/// plus known cloud ASR backends (no hard-coded local model IDs).
pub fn default_asr_backends() -> Vec<String> {
    match ModelCatalog::embedded() {
        Ok(cat) => catalog_asr_backend_ids(&cat),
        Err(_) => CLOUD_ASR_BACKENDS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
    }
}

/// Extract selectable ASR backend IDs from a [`ModelCatalog`] (non-experimental first,
/// recommended first, then experimental), followed by cloud backends.
pub fn catalog_asr_backend_ids(catalog: &ModelCatalog) -> Vec<String> {
    let mut specs: Vec<&ModelSpec> = catalog.by_kind(ModelKind::Asr);
    specs.sort_by_key(|s| (s.experimental, !s.recommended, s.size_bytes, s.id.as_str()));
    let mut out: Vec<String> = specs.into_iter().map(|s| s.id.clone()).collect();
    for cloud in CLOUD_ASR_BACKENDS {
        if !out.iter().any(|existing| existing == cloud) {
            out.push((*cloud).to_string());
        }
    }
    out
}

/// Return the catalog's recommended non-experimental ASR model ID, if any.
pub fn recommended_asr_id(catalog: &ModelCatalog) -> Option<String> {
    catalog
        .recommended(ModelKind::Asr)
        .map(|spec| spec.id.clone())
}

/// Infer the [`EngineKind`] for a model descriptor, honoring explicit `extras.engine_kind` first.
pub fn infer_engine_kind(spec: &ModelSpec, extras: &ModelDescriptorExtras) -> EngineKind {
    if let Some(raw) = extras.engine_kind.as_deref()
        && let Some(kind) = EngineKind::parse(raw)
    {
        return kind;
    }
    match spec.kind {
        ModelKind::Vad => {
            if spec.id.starts_with("tinyasr-lid") || spec.id.starts_with("tinylid") {
                EngineKind::Lid
            } else {
                EngineKind::Vad
            }
        }
        ModelKind::Punctuation => EngineKind::Punctuation,
        ModelKind::Diarization => EngineKind::Diarization,
        ModelKind::Llm => EngineKind::Llm,
        ModelKind::Asr => infer_engine_kind_from_id(&spec.id),
    }
}

/// Infer [`EngineKind`] purely from family prefix when a descriptor omits `engine_kind`.
pub fn infer_engine_kind_from_id(id: &str) -> EngineKind {
    let lower = id.trim().to_ascii_lowercase();
    if lower.starts_with("tinyasr-") || lower == "tinyasr" {
        EngineKind::TinyAsr
    } else if lower.starts_with("whisper-") || lower == "whisper" {
        EngineKind::Whisper
    } else if lower.starts_with("sherpa-") {
        EngineKind::Sherpa
    } else if lower.starts_with("cloud-") {
        EngineKind::Cloud
    } else {
        EngineKind::Other
    }
}

/// Determine whether a model supports live streaming partials.
///
/// Honors runtime `active_asr_streaming` for the active backend, then `extras.streaming`
/// from the descriptor, and finally falls back to family knowledge (`TinyAsr`).
pub fn infer_streaming(
    spec: &ModelSpec,
    engine_kind: EngineKind,
    extras: &ModelDescriptorExtras,
    active_asr: &str,
    active_asr_streaming: Option<bool>,
) -> bool {
    if spec.kind != ModelKind::Asr {
        return false;
    }
    if spec.id == active_asr
        && let Some(live) = active_asr_streaming
    {
        return live;
    }
    if let Some(desc_streaming) = extras.streaming {
        return desc_streaming;
    }
    matches!(engine_kind, EngineKind::TinyAsr)
}

/// Group label for organizing models on the Models screen.
pub fn language_group_for(spec: &ModelSpec) -> &'static str {
    if spec.kind != ModelKind::Asr {
        return "Supporting Models";
    }
    if spec.languages.len() <= 4
        && spec.languages.iter().any(|l| l.eq_ignore_ascii_case("en"))
    {
        return "English";
    }
    if spec
        .languages
        .iter()
        .any(|l| l.eq_ignore_ascii_case("ta") || l.to_ascii_lowercase().starts_with("ta-"))
    {
        return "Tamil & South Indian";
    }
    if spec
        .languages
        .iter()
        .any(|l| l.eq_ignore_ascii_case("hi") || l.to_ascii_lowercase().starts_with("hi-"))
    {
        return "Hindi & Devanagari";
    }
    if spec
        .languages
        .iter()
        .any(|l| l.eq_ignore_ascii_case("gu") || l.eq_ignore_ascii_case("bn"))
    {
        return "Indic";
    }
    if spec.languages.iter().any(|l| l.eq_ignore_ascii_case("mul")) || spec.languages.len() > 4 {
        return "Multilingual";
    }
    if spec.languages.iter().any(|l| {
        matches!(
            l.to_ascii_lowercase().as_str(),
            "es" | "it" | "pt" | "fr" | "de"
        )
    }) {
        return "European";
    }
    "Multilingual"
}

fn language_group_order(group: &str) -> u8 {
    match group {
        "English" => 0,
        "Tamil & South Indian" => 1,
        "Multilingual" => 2,
        "Hindi & Devanagari" => 3,
        "Indic" => 4,
        "European" => 5,
        "Supporting Models" => 6,
        _ => 7,
    }
}

/// Format a model's language list into a compact meta string.
pub fn format_languages_label(languages: &[String]) -> String {
    if languages.is_empty() {
        return "—".to_string();
    }
    if languages.iter().any(|l| l.eq_ignore_ascii_case("mul")) {
        return "Multilingual".to_string();
    }
    if languages.len() > 5 {
        return format!("{} languages", languages.len());
    }
    let mut seen = HashSet::new();
    let mut parts = Vec::new();
    for lang in languages {
        let base = lang
            .split(['-', '_'])
            .next()
            .unwrap_or(lang)
            .to_ascii_uppercase();
        if !base.is_empty() && seen.insert(base.clone()) {
            parts.push(base);
        }
    }
    if parts.is_empty() {
        "—".to_string()
    } else {
        parts.join(" · ")
    }
}

/// Format optional dependency list (e.g. TinyASR's `requires = ["silero-vad-v5"]`).
pub fn format_requires_label(requires: &[String], catalog: &ModelCatalog) -> String {
    if requires.is_empty() {
        return String::new();
    }
    let names: Vec<String> = requires
        .iter()
        .map(|dep_id| {
            catalog
                .by_id(dep_id)
                .map(|s| format!("{} ({})", s.display_name, format_bytes(s.size_bytes)))
                .unwrap_or_else(|| dep_id.clone())
        })
        .collect();
    format!("Includes {}", names.join(", "))
}

/// Build the sorted, grouped list of [`ModelDescriptorView`] entries for Settings → Models.
#[allow(clippy::too_many_arguments)]
pub fn build_model_descriptors<F>(
    catalog: &ModelCatalog,
    statuses: &HashMap<String, ModelStatus>,
    download_phases: &HashMap<String, UiDownloadPhase>,
    failed_errors: &HashMap<String, String>,
    active_asr: &str,
    active_asr_streaming: Option<bool>,
    mut extras_for: F,
) -> Vec<ModelDescriptorView>
where
    F: FnMut(&ModelSpec) -> ModelDescriptorExtras,
{
    let mut rows: Vec<(u8, bool, bool, u64, String, ModelDescriptorView)> = catalog
        .all()
        .iter()
        .map(|spec| {
            let extras = extras_for(spec);
            let engine_kind = infer_engine_kind(spec, &extras);
            let streaming =
                infer_streaming(spec, engine_kind, &extras, active_asr, active_asr_streaming);
            let group = language_group_for(spec);
            let group_ord = language_group_order(group);
            let download_size = if extras.archive_size_bytes > 0 {
                extras.archive_size_bytes
            } else {
                spec.size_bytes
            };

            let status = statuses
                .get(&spec.id)
                .cloned()
                .unwrap_or(ModelStatus::NotInstalled);
            let phase = download_phases.get(&spec.id).copied();
            let err_override = failed_errors.get(&spec.id).cloned();

            let (state, status_label, progress, error_message, disk_bytes) = resolve_model_ui_state(
                spec,
                &status,
                phase,
                err_override,
                active_asr,
                download_size,
            );

            let is_installed = matches!(state, ModelUiState::Installed | ModelUiState::Active);
            let is_active = state == ModelUiState::Active;
            let is_failed = state == ModelUiState::Failed;

            let speed_label = extras.speed_label.clone().unwrap_or_default();
            let accuracy_label = extras.accuracy_label.clone().unwrap_or_default();
            let requires_label = format_requires_label(&extras.requires, catalog);
            let disk_size_label = if disk_bytes > 0 && disk_bytes != download_size {
                format_bytes(disk_bytes)
            } else {
                String::new()
            };

            let view = ModelDescriptorView {
                id: spec.id.clone(),
                display_name: spec.display_name.clone(),
                kind: spec.kind,
                kind_label: model_kind_label(spec.kind),
                engine_kind,
                engine_badge: engine_kind.badge_label(),
                languages: spec.languages.clone(),
                language_group: group,
                languages_label: format_languages_label(&spec.languages),
                show_group_header: false,
                download_size_bytes: download_size,
                size_label: format_bytes(download_size),
                disk_size_label,
                streaming,
                speed_label,
                accuracy_label,
                requires_label,
                recommended: spec.recommended && !spec.experimental,
                experimental: spec.experimental,
                state,
                status_label,
                error_message,
                progress,
                can_activate: spec.kind == ModelKind::Asr && is_installed && !is_active,
                can_delete: is_installed || is_failed,
            };

            (
                group_ord,
                spec.experimental,
                !view.recommended,
                download_size,
                spec.id.clone(),
                view,
            )
        })
        .collect();

    rows.sort_by(|a, b| (a.0, a.1, a.2, a.3, &a.4).cmp(&(b.0, b.1, b.2, b.3, &b.4)));

    let mut out = Vec::with_capacity(rows.len());
    let mut prev_group: Option<&'static str> = None;
    for (_, _, _, _, _, mut view) in rows {
        if prev_group != Some(view.language_group) {
            view.show_group_header = true;
            prev_group = Some(view.language_group);
        }
        out.push(view);
    }
    out
}

fn resolve_model_ui_state(
    spec: &ModelSpec,
    status: &ModelStatus,
    phase: Option<UiDownloadPhase>,
    err_override: Option<String>,
    active_asr: &str,
    fallback_total: u64,
) -> (ModelUiState, String, f32, String, u64) {
    if let Some(err) = err_override {
        return (ModelUiState::Failed, "Failed".to_string(), 0.0, err, 0);
    }
    if matches!(phase, Some(UiDownloadPhase::Verifying)) {
        return (
            ModelUiState::Verifying,
            "Verifying…".to_string(),
            1.0,
            String::new(),
            0,
        );
    }
    if matches!(phase, Some(UiDownloadPhase::Unpacking)) {
        return (
            ModelUiState::Verifying,
            "Unpacking…".to_string(),
            1.0,
            String::new(),
            0,
        );
    }
    match status {
        ModelStatus::Downloading { downloaded, total } => {
            let denom = total.filter(|&t| t > 0).unwrap_or(fallback_total);
            let frac = if denom > 0 {
                (*downloaded as f64 / denom as f64).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            (
                ModelUiState::Downloading,
                format!("Downloading {:.0}%", frac * 100.0),
                frac,
                String::new(),
                0,
            )
        }
        ModelStatus::Installed { size_bytes, .. } => {
            if spec.kind == ModelKind::Asr && spec.id == active_asr {
                (
                    ModelUiState::Active,
                    "Active".to_string(),
                    1.0,
                    String::new(),
                    *size_bytes,
                )
            } else {
                (
                    ModelUiState::Installed,
                    "Installed".to_string(),
                    1.0,
                    String::new(),
                    *size_bytes,
                )
            }
        }
        ModelStatus::Corrupt { reason } => (
            ModelUiState::Failed,
            "Failed".to_string(),
            0.0,
            reason.clone(),
            0,
        ),
        ModelStatus::NotInstalled => (
            ModelUiState::Available,
            "Available".to_string(),
            0.0,
            String::new(),
            0,
        ),
    }
}

/// Map a preset selector index to its canonical hotkey binding string.
/// Returns `None` for the `Custom` option (`3` or out of range).
pub fn preset_to_binding(idx: i32) -> Option<&'static str> {
    match idx {
        0 => Some("Ctrl+Super"),
        1 => Some("CapsLock"),
        2 => Some("Alt"),
        _ => None,
    }
}

/// Map a hotkey binding string back to its preset index (`3` = `Custom`).
pub fn binding_to_preset_index(binding: &str) -> i32 {
    let norm: String = binding
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match norm.as_str() {
        "ctrl+super" | "ctrl+win" | "control+super" | "control+win" => 0,
        "capslock" => 1,
        "alt" | "altright" | "rightalt" => 2,
        _ => 3,
    }
}

/// Format a byte count into a compact human-readable label (e.g. `464.0 MB`).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;

    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Format a duration in milliseconds as `M:SS` or `H:MM:SS`.
pub fn format_duration_ms(ms: i64) -> String {
    let total_s = (ms.max(0)) / 1000;
    let h = total_s / 3600;
    let m = (total_s % 3600) / 60;
    let s = total_s % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Format saved time in seconds as `45s`, `12m`, or `2h 15m`.
pub fn format_time_saved(seconds: i64) -> String {
    let s = seconds.max(0);
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m", s / 60)
    } else {
        let h = s / 3600;
        let m = (s % 3600) / 60;
        format!("{h}h {m}m")
    }
}

/// Format average dictation speed in WPM.
pub fn format_wpm(wpm: f64) -> String {
    if !wpm.is_finite() || wpm <= 0.0 {
        "0 WPM".to_string()
    } else {
        format!("{:.0} WPM", wpm.round())
    }
}

/// Format a word count with thousands separators.
pub fn format_count(n: i64) -> String {
    let s = n.max(0).to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

/// Format a Unix epoch millisecond timestamp as local `YYYY-MM-DD HH:MM`.
pub fn format_timestamp_ms(ms: i64) -> String {
    let dt = DateTime::<Utc>::from_timestamp_millis(ms).unwrap_or(DateTime::<Utc>::UNIX_EPOCH);
    dt.with_timezone(&Local)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

/// Return a warm time-of-day greeting for a 24-hour clock value (`0..=23`).
pub fn greeting_for_hour(hour_24: u32) -> &'static str {
    match hour_24 % 24 {
        5..=11 => "Good morning",
        12..=16 => "Good afternoon",
        _ => "Good evening",
    }
}

/// Return the current local time-of-day greeting.
pub fn current_greeting() -> &'static str {
    greeting_for_hour(Local::now().hour())
}

/// Return a personalized greeting such as `"Good evening, Yash."` or `"Good evening."`.
pub fn personalized_greeting(hour_24: u32, user_name: Option<&str>) -> String {
    let base = greeting_for_hour(hour_24);
    match user_name.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => format!("{base}, {name}."),
        None => format!("{base}."),
    }
}

/// Return the current local personalized greeting.
pub fn current_personalized_greeting(user_name: Option<&str>) -> String {
    personalized_greeting(Local::now().hour(), user_name)
}

/// Format a Unix epoch millisecond timestamp as local `HH:MM` for tabular history rows.
pub fn format_short_time_ms(ts_ms: i64) -> String {
    let dt = DateTime::<Utc>::from_timestamp_millis(ts_ms).unwrap_or(DateTime::<Utc>::UNIX_EPOCH);
    dt.with_timezone(&Local).format("%H:%M").to_string()
}

/// Return parsed shortcut keycap labels for rendering hotkey hints.
pub fn parse_shortcut_keycaps(binding: &str) -> Vec<String> {
    let trimmed = binding.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let cleaned = trimmed
        .split_whitespace()
        .take_while(|tok| {
            !tok.eq_ignore_ascii_case("double-tap") && !tok.eq_ignore_ascii_case("hold")
        })
        .collect::<Vec<_>>()
        .join(" ");
    cleaned
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|part| match part.to_ascii_lowercase().as_str() {
            "super" | "meta" | "win" | "windows" => "Win".to_string(),
            "ctrl" | "control" => "Ctrl".to_string(),
            "alt" | "option" => "Alt".to_string(),
            "shift" => "Shift".to_string(),
            "escape" | "esc" => "Esc".to_string(),
            "space" => "Space".to_string(),
            "capslock" => "Caps Lock".to_string(),
            "altright" | "rightalt" => "Right Alt".to_string(),
            _ => part.to_string(),
        })
        .collect()
}

/// Format a shortcut string into a human-friendly label (e.g. `"Ctrl + Win"`).
pub fn format_shortcut_display(binding: &str) -> String {
    parse_shortcut_keycaps(binding).join(" + ")
}

/// Return a compact monospace engine + optional latency tag derived purely by family prefix
/// (no hard-coded individual model IDs).
pub fn format_engine_tag(asr: &str, latency_ms: Option<i64>) -> String {
    let trimmed = asr.trim();
    let compact = trimmed
        .strip_prefix("cloud-")
        .or_else(|| trimmed.strip_prefix("sherpa-"))
        .unwrap_or(trimmed);
    match latency_ms {
        Some(ms) if ms >= 0 => format!("{compact} · {ms}ms"),
        _ => compact.to_string(),
    }
}

/// Compute normalized waveform bar heights in `[0.12, 1.0]` for the floating overlay pill.
pub fn compute_wave_bars(level: f32, phase: f32, count: usize) -> Vec<f32> {
    if count == 0 {
        return Vec::new();
    }
    let level = level.clamp(0.0, 1.0);
    let mid = (count as f32 - 1.0) / 2.0;
    (0..count)
        .map(|i| {
            let dist = ((i as f32) - mid).abs() / mid.max(1.0);
            let envelope = 1.0 - 0.58 * dist * dist;
            let ripple = 0.72 + 0.28 * (phase + i as f32 * 0.85).sin();
            (0.14 + level * 0.86 * envelope * ripple).clamp(0.12, 1.0)
        })
        .collect()
}

/// Map a `DictationState` to `(overlay_pill_state, human_label, tray_visual_state)`.
pub fn map_dictation_state(state: &DictationState) -> (&'static str, String, TrayVisualState) {
    match state {
        DictationState::Idle => ("idle", "Idle".into(), TrayVisualState::Idle),
        DictationState::Arming => ("listening", "Starting…".into(), TrayVisualState::Listening),
        DictationState::Recording => ("listening", "Listening…".into(), TrayVisualState::Listening),
        DictationState::Finalizing => (
            "processing",
            "Finalizing…".into(),
            TrayVisualState::Processing,
        ),
        DictationState::Transcribing => (
            "processing",
            "Transcribing…".into(),
            TrayVisualState::Processing,
        ),
        DictationState::PostProcessing => (
            "processing",
            "Cleaning up…".into(),
            TrayVisualState::Processing,
        ),
        DictationState::Refining => (
            "processing",
            "Refining…".into(),
            TrayVisualState::Processing,
        ),
        DictationState::Inserting => (
            "processing",
            "Inserting…".into(),
            TrayVisualState::Processing,
        ),
        DictationState::Saved => ("done", "Saved".into(), TrayVisualState::Idle),
        DictationState::Cancelled => ("idle", "Cancelled".into(), TrayVisualState::Idle),
        DictationState::Error(msg) => ("error", format!("Error: {msg}"), TrayVisualState::Idle),
    }
}

/// Map `RetentionPolicy` to the Settings ComboBox index.
pub fn retention_to_index(policy: RetentionPolicy) -> i32 {
    match policy {
        RetentionPolicy::Forever => 0,
        RetentionPolicy::Days(d) if d <= 7 => 2,
        RetentionPolicy::Days(_) => 1,
        RetentionPolicy::Never => 3,
    }
}

/// Map the Settings ComboBox index back to a `RetentionPolicy`.
pub fn index_to_retention(idx: i32) -> RetentionPolicy {
    match idx {
        0 => RetentionPolicy::Forever,
        2 => RetentionPolicy::Days(7),
        3 => RetentionPolicy::Never,
        _ => RetentionPolicy::Days(30),
    }
}

/// Human-readable label for OS permission status.
pub fn permission_label(status: PermissionStatus) -> &'static str {
    match status {
        PermissionStatus::Granted => "Granted",
        PermissionStatus::Denied => "Denied",
        PermissionStatus::NotDetermined => "Not Set",
        PermissionStatus::NotRequired => "Not Required",
    }
}

/// Human-readable badge text for a model kind.
pub fn model_kind_label(kind: ModelKind) -> &'static str {
    match kind {
        ModelKind::Asr => "ASR",
        ModelKind::Vad => "VAD",
        ModelKind::Llm => "LLM",
        ModelKind::Diarization => "DIAR",
        ModelKind::Punctuation => "PUNCT",
    }
}

/// Convert `ModelStatus` into `(label, installed, downloading, corrupt, progress_0_1)`.
pub fn model_status_info(status: &ModelStatus) -> (String, bool, bool, bool, f32) {
    match status {
        ModelStatus::NotInstalled => ("Not installed".into(), false, false, false, 0.0),
        ModelStatus::Downloading { downloaded, total } => {
            let frac = match total {
                Some(t) if *t > 0 => (*downloaded as f64 / *t as f64).clamp(0.0, 1.0) as f32,
                _ => 0.0,
            };
            (format!("{:.0}%", frac * 100.0), false, true, false, frac)
        }
        ModelStatus::Installed { .. } => ("Installed".into(), true, false, false, 1.0),
        ModelStatus::Corrupt { .. } => ("Corrupt".into(), false, false, true, 0.0),
    }
}

/// Case-insensitive substring filter for Dictionary and Snippets rows.
pub fn matches_query(query: &str, fields: &[&str]) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    fields.iter().any(|f| f.to_lowercase().contains(&q))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(id: &str, kind: ModelKind, langs: &[&str], size: u64, rec: bool) -> ModelSpec {
        ModelSpec {
            id: id.into(),
            display_name: id.into(),
            kind,
            version: "1".into(),
            download_url: "https://example.com/m".into(),
            sha256: String::new(),
            sha256_verified: false,
            size_bytes: size,
            min_vram_mb: 0,
            license: "Apache-2.0".into(),
            languages: langs.iter().map(|s| (*s).to_string()).collect(),
            recommended: rec,
            experimental: false,
            filename: "m.bin".into(),
            files: vec![],
            compression: None,
            requires: vec![],
            archive_size_bytes: 0,
            engine_kind: String::new(),
            streaming: false,
        }
    }

    #[test]
    fn formatters_produce_expected_output() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GB");

        assert_eq!(format_duration_ms(0), "0:00");
        assert_eq!(format_duration_ms(65_000), "1:05");
        assert_eq!(format_duration_ms(3_723_000), "1:02:03");

        assert_eq!(format_time_saved(42), "42s");
        assert_eq!(format_time_saved(180), "3m");
        assert_eq!(format_time_saved(3_900), "1h 5m");

        assert_eq!(format_wpm(0.0), "0 WPM");
        assert_eq!(format_wpm(142.6), "143 WPM");

        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(12_345), "12,345");
        assert_eq!(format_count(1_234_567), "1,234,567");
    }

    #[test]
    fn descriptor_layer_infers_engines_streaming_and_groups() {
        let cat = ModelCatalog::from_specs(vec![
            spec(
                "tinyasr-ta",
                ModelKind::Asr,
                &["ta", "te"],
                38_700_000,
                true,
            ),
            spec("tinyasr-en", ModelKind::Asr, &["en"], 33_400_000, true),
            spec(
                "whisper-sample",
                ModelKind::Asr,
                &["mul"],
                140_000_000,
                false,
            ),
            spec("silero-vad-v5", ModelKind::Vad, &["mul"], 2_300_000, true),
        ]);

        let mut statuses = HashMap::new();
        statuses.insert(
            "tinyasr-ta".into(),
            ModelStatus::Installed {
                path: "/m/ta".into(),
                size_bytes: 55_000_000,
            },
        );
        statuses.insert(
            "whisper-sample".into(),
            ModelStatus::Downloading {
                downloaded: 35_000_000,
                total: None,
            },
        );

        let mut phases = HashMap::new();
        phases.insert("silero-vad-v5".into(), UiDownloadPhase::Verifying);

        let mut errors = HashMap::new();
        errors.insert("tinyasr-en".into(), "network timeout".into());

        let views = build_model_descriptors(
            &cat,
            &statuses,
            &phases,
            &errors,
            "tinyasr-ta",
            Some(true),
            |s| {
                if s.id == "tinyasr-ta" {
                    ModelDescriptorExtras {
                        engine_kind: Some("tinyasr".into()),
                        streaming: Some(true),
                        requires: vec!["silero-vad-v5".into()],
                        archive_size_bytes: 38_700_000,
                        speed_label: Some("Fast".into()),
                        ..Default::default()
                    }
                } else {
                    ModelDescriptorExtras::default()
                }
            },
        );

        assert_eq!(views.len(), 4);
        assert!(views[0].show_group_header);
        assert_eq!(views[0].language_group, "English");
        assert_eq!(views[0].state, ModelUiState::Failed);
        assert_eq!(views[0].error_message, "network timeout");
        assert!(views[0].can_delete);

        let ta = views.iter().find(|v| v.id == "tinyasr-ta").unwrap();
        assert_eq!(ta.engine_kind, EngineKind::TinyAsr);
        assert_eq!(ta.engine_badge, "TinyASR");
        assert!(ta.streaming);
        assert_eq!(ta.state, ModelUiState::Active);
        assert!(!ta.can_activate);
        assert!(ta.can_delete);
        assert!(ta.requires_label.contains("silero-vad-v5"));
        assert!(!ta.disk_size_label.is_empty());

        let ws = views.iter().find(|v| v.id == "whisper-sample").unwrap();
        assert_eq!(ws.engine_kind, EngineKind::Whisper);
        assert!(!ws.streaming);
        assert_eq!(ws.state, ModelUiState::Downloading);
        assert!((ws.progress - 0.25).abs() < 1e-4);

        let vad = views.iter().find(|v| v.id == "silero-vad-v5").unwrap();
        assert_eq!(vad.state, ModelUiState::Verifying);
        assert_eq!(vad.status_label, "Verifying…");
    }

    #[test]
    fn embedded_catalog_places_tinyasr_en_first_under_english_with_metadata() {
        let cat = ModelCatalog::embedded().expect("embedded catalog");
        let views = build_model_descriptors(
            &cat,
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            "tinyasr-en",
            Some(true),
            |spec| ModelDescriptorExtras {
                engine_kind: (!spec.engine_kind.is_empty()).then(|| spec.engine_kind.clone()),
                streaming: Some(spec.streaming),
                compression: spec.compression.clone(),
                requires: spec.requires.clone(),
                archive_size_bytes: spec.archive_size_bytes,
                ..Default::default()
            },
        );
        let first = &views[0];
        assert_eq!(first.id, "tinyasr-en");
        assert_eq!(first.language_group, "English");
        assert!(first.show_group_header);
        assert_eq!(first.engine_kind, EngineKind::TinyAsr);
        assert!(first.streaming);
        assert!(first.recommended);
        assert!(
            first.requires_label.contains("Silero VAD v5"),
            "expected requires_label to mention Silero VAD v5, got {:?}",
            first.requires_label
        );
    }

    #[test]
    fn default_asr_backends_comes_from_catalog() {
        let ids = default_asr_backends();
        assert!(ids.iter().any(|id| id == "cloud-openai"));
        assert!(ids.iter().any(|id| id == "cloud-deepgram"));
        assert!(ids.len() > 2);
    }

    #[test]
    fn wave_bars_stay_bounded_and_peak_in_center() {
        let silent = compute_wave_bars(0.0, 0.0, 9);
        assert_eq!(silent.len(), 9);
        assert!(silent.iter().all(|&v| (0.12..=0.20).contains(&v)));

        let loud = compute_wave_bars(1.0, 0.0, 9);
        assert!(loud.iter().all(|&v| (0.12..=1.0).contains(&v)));
        assert!(loud[4] > loud[0]);
    }

    #[test]
    fn retention_roundtrip_and_state_mapping() {
        assert_eq!(retention_to_index(RetentionPolicy::Forever), 0);
        assert_eq!(retention_to_index(RetentionPolicy::Days(30)), 1);
        assert_eq!(retention_to_index(RetentionPolicy::Days(7)), 2);
        assert_eq!(retention_to_index(RetentionPolicy::Never), 3);
        assert_eq!(index_to_retention(0), RetentionPolicy::Forever);
        assert_eq!(index_to_retention(1), RetentionPolicy::Days(30));
        assert_eq!(index_to_retention(2), RetentionPolicy::Days(7));
        assert_eq!(index_to_retention(3), RetentionPolicy::Never);

        let (pill, label, tray) = map_dictation_state(&DictationState::Recording);
        assert_eq!(pill, "listening");
        assert_eq!(label, "Listening…");
        assert_eq!(tray, TrayVisualState::Listening);

        let (pill, _, tray) = map_dictation_state(&DictationState::Refining);
        assert_eq!(pill, "processing");
        assert_eq!(tray, TrayVisualState::Processing);

        let (pill, msg, tray) = map_dictation_state(&DictationState::Error("mic lost".into()));
        assert_eq!(pill, "error");
        assert!(msg.contains("mic lost"));
        assert_eq!(tray, TrayVisualState::Idle);
    }

    #[test]
    fn model_status_progress_mapping() {
        let (lbl, inst, dl, corr, prog) = model_status_info(&ModelStatus::Downloading {
            downloaded: 25,
            total: Some(100),
        });
        assert_eq!(lbl, "25%");
        assert!(!inst && dl && !corr);
        assert!((prog - 0.25).abs() < 1e-5);
    }

    #[test]
    fn greeting_covers_all_day_periods() {
        assert_eq!(greeting_for_hour(0), "Good evening");
        assert_eq!(greeting_for_hour(4), "Good evening");
        assert_eq!(greeting_for_hour(5), "Good morning");
        assert_eq!(greeting_for_hour(11), "Good morning");
        assert_eq!(greeting_for_hour(12), "Good afternoon");
        assert_eq!(greeting_for_hour(16), "Good afternoon");
        assert_eq!(greeting_for_hour(17), "Good evening");
        assert_eq!(greeting_for_hour(23), "Good evening");
        assert!(!current_greeting().is_empty());
    }

    #[test]
    fn short_time_format_is_hh_mm() {
        let s = format_short_time_ms(1_735_200_000_000);
        assert_eq!(s.len(), 5);
        let bytes = s.as_bytes();
        assert!(bytes[0].is_ascii_digit());
        assert!(bytes[1].is_ascii_digit());
        assert_eq!(bytes[2], b':');
        assert!(bytes[3].is_ascii_digit());
        assert!(bytes[4].is_ascii_digit());
    }

    #[test]
    fn shortcut_keycaps_parse_cleanly() {
        assert_eq!(parse_shortcut_keycaps("Ctrl+Super"), vec!["Ctrl", "Win"]);
        assert_eq!(
            parse_shortcut_keycaps("Alt+Shift+Space"),
            vec!["Alt", "Shift", "Space"]
        );
        assert_eq!(
            parse_shortcut_keycaps("Ctrl+Super double-tap"),
            vec!["Ctrl", "Win"]
        );
        assert_eq!(parse_shortcut_keycaps("Escape"), vec!["Esc"]);
        assert!(parse_shortcut_keycaps("   ").is_empty());
        assert_eq!(format_shortcut_display("Ctrl+Super"), "Ctrl + Win");
    }

    #[test]
    fn engine_tag_strips_known_prefixes_and_formats_latency() {
        assert_eq!(
            format_engine_tag("sherpa-parakeet", Some(410)),
            "parakeet · 410ms"
        );
        assert_eq!(
            format_engine_tag("whisper-turbo", Some(820)),
            "whisper-turbo · 820ms"
        );
        assert_eq!(format_engine_tag("cloud-deepgram", None), "deepgram");
        assert_eq!(
            format_engine_tag("tinyasr-ta", Some(120)),
            "tinyasr-ta · 120ms"
        );
        assert_eq!(format_engine_tag("custom-asr", Some(-1)), "custom-asr");
        assert_eq!(format_engine_tag("custom-asr", Some(0)), "custom-asr · 0ms");
    }

    #[test]
    fn matches_query_supports_unicode_and_tamil() {
        assert!(matches_query("", &["anything"]));
        assert!(matches_query("agama", &["AgamAI", "notes"]));
        assert!(matches_query("வணக்கம்", &["vanakkam", "வணக்கம் நண்பா"]));
        assert!(!matches_query("missing", &["alpha", "beta"]));
    }

    #[test]
    fn personalized_greeting_trims_and_omits_blank_name() {
        assert_eq!(
            personalized_greeting(9, Some("Yash")),
            "Good morning, Yash."
        );
        assert_eq!(
            personalized_greeting(14, Some("  Maya  ")),
            "Good afternoon, Maya."
        );
        assert_eq!(personalized_greeting(20, Some("   ")), "Good evening.");
        assert_eq!(personalized_greeting(20, None), "Good evening.");
    }

    #[test]
    fn shortcut_presets_roundtrip_cleanly() {
        assert_eq!(SHORTCUT_PRESETS.len(), 4);
        assert_eq!(preset_to_binding(0), Some("Ctrl+Super"));
        assert_eq!(preset_to_binding(1), Some("CapsLock"));
        assert_eq!(preset_to_binding(2), Some("Alt"));
        assert_eq!(preset_to_binding(3), None);

        assert_eq!(binding_to_preset_index("Ctrl+Super"), 0);
        assert_eq!(binding_to_preset_index("ctrl + win"), 0);
        assert_eq!(binding_to_preset_index("CapsLock"), 1);
        assert_eq!(binding_to_preset_index("Alt"), 2);
        assert_eq!(binding_to_preset_index("AltRight"), 2);
        assert_eq!(binding_to_preset_index("Ctrl+Shift+Space"), 3);
        assert_eq!(parse_shortcut_keycaps("CapsLock"), vec!["Caps Lock"]);
        assert_eq!(parse_shortcut_keycaps("AltRight"), vec!["Right Alt"]);
    }
}
