//! Pure-Rust view-model formatters and state-mapping helpers.

use agam_core::{DictationState, RetentionPolicy};
use agam_models::{ModelKind, ModelStatus};
use agam_platform::PermissionStatus;
use chrono::{DateTime, Local, Timelike, Utc};

use crate::icons::TrayVisualState;

/// Default selectable ASR backend IDs surfaced in Settings and the system tray submenu.
pub const DEFAULT_ASR_BACKENDS: &[&str] = &[
    "whisper-base",
    "whisper-tiny-en",
    "whisper-tiny",
    "whisper-base-en",
    "whisper-small",
    "whisper-turbo",
    "cloud-openai",
    "cloud-deepgram",
];

/// Default selectable LLM refiner backend IDs surfaced in Settings and the system tray submenu.
pub const DEFAULT_LLM_BACKENDS: &[&str] = &["rules", "off", "ollama", "openai_compat", "gemini"];

/// One-click push-to-talk presets surfaced in Settings and Onboarding.
/// Order matches [`preset_to_binding`] and [`binding_to_preset_index`].
pub const SHORTCUT_PRESETS: &[&str] = &["Ctrl + Win", "Hold Caps Lock", "Hold Alt", "Custom"];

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

/// Return the compact pill state color key and label for overlay pill rendering checks.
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

/// Return a compact monospace engine + optional latency tag (e.g. `"parakeet · 410ms"`).
pub fn format_engine_tag(asr: &str, latency_ms: Option<i64>) -> String {
    let compact = match asr.trim() {
        "sherpa-parakeet" => "parakeet",
        "sherpa-moonshine-base" => "moonshine",
        "whisper-tiny-en" => "whisper-tiny-en",
        "whisper-tiny" => "whisper-tiny",
        "whisper-base-en" => "whisper-base-en",
        "whisper-turbo" => "whisper",
        "whisper-small" => "whisper-sm",
        "whisper-base" => "whisper-base",
        "cloud-openai" => "openai",
        "cloud-deepgram" => "deepgram",
        other => other,
    };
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn engine_tag_compacts_known_ids_and_formats_latency() {
        assert_eq!(
            format_engine_tag("sherpa-parakeet", Some(410)),
            "parakeet · 410ms"
        );
        assert_eq!(
            format_engine_tag("whisper-turbo", Some(820)),
            "whisper · 820ms"
        );
        assert_eq!(
            format_engine_tag("sherpa-moonshine-base", None),
            "moonshine"
        );
        assert_eq!(format_engine_tag("custom-asr", Some(-1)), "custom-asr");
        assert_eq!(format_engine_tag("custom-asr", Some(0)), "custom-asr · 0ms");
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
