//! Pure-Rust state machine, catalog helpers, and honest gating logic for the
//! 7-step "Get Started" onboarding flow.
//!
//! Design invariant: **zero fake completion.** Clicking Continue, launching Notepad,
//! copying the sample prompt, or switching presets NEVER marks a step `Done`.
//! Every step reflects real application / hardware state.

use std::collections::{BTreeMap, BTreeSet};

use agam_core::config::OnboardingStepStatus;
use agam_core::{Config, PasteOutcome};
use agam_models::{ModelCatalog, ModelKind, ModelSpec};
use agam_platform::{HotkeyEvent, HotkeyKind, InsertionEvent, KeyStateEvent};

use crate::models_vm::format_bytes;

/// Total number of onboarding steps.
pub const ONBOARDING_TOTAL_STEPS: u8 = 7;

/// Minimum RMS amplitude treated as voice activity during Step 3.
pub const MIC_RMS_THRESHOLD: f32 = 0.015;

/// Cumulative duration of real speech above [`MIC_RMS_THRESHOLD`] required to verify Step 3.
pub const MIC_SPEECH_REQUIRED_MS: u64 = 300;

/// Cap per-frame elapsed time credited to Step 3 so a single stalled callback cannot spoof 300 ms.
pub const MIC_MAX_FRAME_DELTA_MS: u64 = 120;

/// Sample prompt copied when the user clicks "Copy prompt" in Step 6 (does NOT complete Step 6).
pub const SAMPLE_EXTERNAL_PROMPT: &str = "Testing Agam dictation in another app.";

/// Suggested phrases shown on Step 5 (Practice).
pub const PRACTICE_PHRASES_EN: &[&str] = &[
    "Agam keeps my notes private on this PC.",
    "Schedule a quick sync tomorrow at ten.",
    "Remind me to send the revised draft.",
];

/// Suggested Tamil phrases shown on Step 5 when Tamil is selected.
pub const PRACTICE_PHRASES_TA: &[&str] = &[
    "வணக்கம், இது அகத்தின் குரல் தட்டச்சு சோதனை.",
    "நாளை காலை பத்து மணிக்கு சந்திப்பு உள்ளது.",
];

/// Suggested bilingual phrases shown on Step 5 when Tamil + English is selected.
pub const PRACTICE_PHRASES_TA_EN: &[&str] = &[
    "வணக்கம், Agam keeps my notes private on this PC.",
    "Tomorrow காலை meeting பத்து மணிக்கு.",
];

/// Language choice offered in Onboarding Step 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnboardingLanguageOption {
    pub code: String,
    pub label: String,
    pub native_hint: String,
}

/// Recommended model card metadata derived strictly from `ModelCatalog`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecommendedModelCard {
    pub id: String,
    pub display_name: String,
    pub size_bytes: u64,
    pub size_label: String,
    pub speed_label: String,
    pub on_device: bool,
    pub streaming: bool,
    pub languages_label: String,
}

/// Build the Step 2 language picker options from the core defaults (`en`, `ta`, `ta-en`)
/// plus any additional concrete language codes advertised by non-experimental ASR models.
pub fn language_options_from_catalog(catalog: &ModelCatalog) -> Vec<OnboardingLanguageOption> {
    let mut options = vec![
        OnboardingLanguageOption {
            code: "en".into(),
            label: "English".into(),
            native_hint: "English".into(),
        },
        OnboardingLanguageOption {
            code: "ta".into(),
            label: "Tamil".into(),
            native_hint: "தமிழ்".into(),
        },
        OnboardingLanguageOption {
            code: "ta-en".into(),
            label: "Tamil + English".into(),
            native_hint: "தமிழ் + English".into(),
        },
    ];

    let mut seen: BTreeSet<String> = options.iter().map(|o| o.code.clone()).collect();
    let mut extra_codes: BTreeSet<String> = BTreeSet::new();

    for spec in catalog.by_kind(ModelKind::Asr) {
        if spec.experimental {
            continue;
        }
        for lang in &spec.languages {
            let norm = lang.trim().to_ascii_lowercase();
            if norm.is_empty() || norm == "mul" || seen.contains(&norm) {
                continue;
            }
            extra_codes.insert(norm);
        }
    }

    for code in extra_codes {
        let label = language_display_name(&code);
        options.push(OnboardingLanguageOption {
            native_hint: label.clone(),
            code: code.clone(),
            label,
        });
        seen.insert(code);
    }

    options
}

fn language_display_name(code: &str) -> String {
    let base = code.split('-').next().unwrap_or(code);
    match base {
        "en" => "English",
        "ta" => "Tamil",
        "hi" => "Hindi",
        "te" => "Telugu",
        "kn" => "Kannada",
        "ml" => "Malayalam",
        "mr" => "Marathi",
        "gu" => "Gujarati",
        "bn" => "Bengali",
        "pa" => "Punjabi",
        "si" => "Sinhala",
        "or" => "Odia",
        "as" => "Assamese",
        "ur" => "Urdu",
        "es" => "Spanish",
        "fr" => "French",
        "de" => "German",
        "it" => "Italian",
        "pt" => "Portuguese",
        "ru" => "Russian",
        "uk" => "Ukrainian",
        _ => return code.to_ascii_uppercase(),
    }
    .to_string()
}

/// Select the recommended non-experimental ASR model for a requested language code.
///
/// Mirrors the `ModelCatalog::recommended_for_language` lookup order documented in
/// `ASR_UI_CONTRACT.md` without hard-coding TinyASR-only or Whisper-only IDs:
/// 1. For bilingual `"ta-en"`, prefer a multilingual (`"mul"`) model or one listing both `"ta"` and `"en"`.
/// 2. Exact language match (preferring `recommended = true`, then smallest download size).
/// 3. Base subtag match (e.g. `"hi-deva"` -> `"hi"`).
/// 4. Multilingual (`"mul"`) fallback.
/// 5. `catalog.recommended(ModelKind::Asr)`.
pub fn recommend_model_for_language<'a>(
    catalog: &'a ModelCatalog,
    lang: &str,
) -> Option<&'a ModelSpec> {
    let norm = lang.trim().to_ascii_lowercase();
    let candidates: Vec<&ModelSpec> = catalog
        .by_kind(ModelKind::Asr)
        .into_iter()
        .filter(|s| !s.experimental)
        .collect();

    let pick_best = |mut list: Vec<&'a ModelSpec>| -> Option<&'a ModelSpec> {
        list.sort_by_key(|s| (!s.recommended, s.size_bytes, s.id.as_str()));
        list.into_iter().next()
    };

    if norm == "ta-en" {
        let both: Vec<&ModelSpec> = candidates
            .iter()
            .copied()
            .filter(|s| {
                let has_ta = s.languages.iter().any(|l| l.eq_ignore_ascii_case("ta"));
                let has_en = s.languages.iter().any(|l| l.eq_ignore_ascii_case("en"));
                has_ta && has_en
            })
            .collect();
        if let Some(m) = pick_best(both) {
            return Some(m);
        }
        let streaming_ta: Vec<&ModelSpec> = candidates
            .iter()
            .copied()
            .filter(|s| {
                s.streaming
                    && s.languages.iter().any(|l| {
                        l.eq_ignore_ascii_case("ta") || l.to_ascii_lowercase().starts_with("ta-")
                    })
            })
            .collect();
        if let Some(m) = pick_best(streaming_ta) {
            return Some(m);
        }
        let mul: Vec<&ModelSpec> = candidates
            .iter()
            .copied()
            .filter(|s| s.languages.iter().any(|l| l.eq_ignore_ascii_case("mul")))
            .collect();
        if let Some(m) = pick_best(mul) {
            return Some(m);
        }
    }

    let exact: Vec<&ModelSpec> = candidates
        .iter()
        .copied()
        .filter(|s| s.languages.iter().any(|l| l.eq_ignore_ascii_case(&norm)))
        .collect();
    if let Some(m) = pick_best(exact) {
        return Some(m);
    }

    if let Some(base) = norm.split('-').next()
        && base != norm
    {
        let base_match: Vec<&ModelSpec> = candidates
            .iter()
            .copied()
            .filter(|s| s.languages.iter().any(|l| l.eq_ignore_ascii_case(base)))
            .collect();
        if let Some(m) = pick_best(base_match) {
            return Some(m);
        }
    }

    let mul: Vec<&ModelSpec> = candidates
        .iter()
        .copied()
        .filter(|s| s.languages.iter().any(|l| l.eq_ignore_ascii_case("mul")))
        .collect();
    if let Some(m) = pick_best(mul) {
        return Some(m);
    }

    catalog.recommended(ModelKind::Asr)
}

/// Convert a [`ModelSpec`] into a display card for Onboarding Step 2.
pub fn recommended_model_card(spec: &ModelSpec) -> RecommendedModelCard {
    let speed_label = if spec.size_bytes <= 90_000_000 {
        "Very fast".to_string()
    } else if spec.size_bytes <= 220_000_000 {
        "Fast".to_string()
    } else if spec.size_bytes <= 500_000_000 {
        "Balanced".to_string()
    } else {
        "High accuracy".to_string()
    };

    let languages_label = if spec.languages.iter().any(|l| l.eq_ignore_ascii_case("mul")) {
        "Multilingual (99+ languages)".to_string()
    } else {
        spec.languages
            .iter()
            .map(|c| language_display_name(&c.to_ascii_lowercase()))
            .collect::<Vec<_>>()
            .join(", ")
    };

    RecommendedModelCard {
        id: spec.id.clone(),
        display_name: spec.display_name.clone(),
        size_bytes: spec.size_bytes,
        size_label: format_bytes(spec.size_bytes),
        speed_label,
        on_device: !spec.id.starts_with("cloud-"),
        streaming: spec.streaming,
        languages_label,
    }
}

/// Return suggested practice phrases matching the selected language code.
pub fn practice_phrases_for_language(lang: &str) -> &'static [&'static str] {
    match lang.trim().to_ascii_lowercase().as_str() {
        "ta" => PRACTICE_PHRASES_TA,
        "ta-en" => PRACTICE_PHRASES_TA_EN,
        _ => PRACTICE_PHRASES_EN,
    }
}

/// Returns `true` iff the microphone capture stream should be open right now.
///
/// Strictly gated to Onboarding Step 3 while the Hub window is visible and on the Onboarding tab.
pub fn should_mic_be_open(hub_visible: bool, current_tab: i32, onboarding_step: u8) -> bool {
    hub_visible && current_tab == 6 && onboarding_step == 3
}

/// Returns `true` if `target_process` / `target_pid` belongs to Agam itself (which must be
/// rejected by Onboarding Step 6).
pub fn is_agam_process(
    target_process: Option<&str>,
    target_pid: Option<u32>,
    self_pid: u32,
) -> bool {
    if target_pid == Some(self_pid) {
        return true;
    }
    let Some(proc_name) = target_process.map(str::trim).filter(|s| !s.is_empty()) else {
        // Unknown target process cannot be honestly proven to be an external app.
        return true;
    };
    let lower = proc_name.to_ascii_lowercase();
    let file_name = lower.rsplit(['\\', '/']).next().unwrap_or(&lower);
    file_name == "agam.exe" || file_name == "agam"
}

/// Count words in a transcription string (Unicode-aware, safe for Tamil + English).
pub fn count_words(text: &str) -> usize {
    text.split_whitespace().count()
}

/// Honest status snapshot for a single step row in Step 7 summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnboardingStepSummary {
    pub step: u8,
    pub title: String,
    pub status: OnboardingStepStatus,
    pub detail: String,
}

/// Full in-memory state machine for the 7-step onboarding experience.
#[derive(Debug, Clone)]
pub struct OnboardingVm {
    pub current_step: u8,
    pub steps: [OnboardingStepStatus; ONBOARDING_TOTAL_STEPS as usize],
    pub skipped_setup: bool,
    pub completed: bool,

    // Step 2: Language & Model
    pub selected_language: String,
    pub selected_model_id: String,
    pub download_started: bool,
    pub model_downloading: bool,
    pub model_download_progress: f32,
    pub model_download_error: String,
    pub model_file_exists: bool,
    pub model_sha_verified: bool,
    pub asr_ready: bool,

    // Step 3: Microphone RMS gating
    pub mic_level: f32,
    pub mic_speech_ms: u64,
    pub mic_status: String,
    pub mic_error: String,

    // Step 4: Live physical keycaps & shortcut confirmation
    /// Maps canonical keycap label -> set of physical virtual-key codes currently held down.
    pressed_key_map: BTreeMap<String, BTreeSet<u32>>,
    pub shortcut_confirmed: bool,
    pub shortcut_last_feedback: String,

    // Step 5: Practice transcription
    pub practice_text: String,
    pub practice_word_count: usize,

    // Step 6: External app injection
    pub external_app_target: Option<String>,
    pub prompt_copied: bool,
    pub notepad_launched: bool,
}

impl Default for OnboardingVm {
    fn default() -> Self {
        Self {
            current_step: 1,
            steps: [OnboardingStepStatus::Pending; ONBOARDING_TOTAL_STEPS as usize],
            skipped_setup: false,
            completed: false,

            selected_language: "en".to_string(),
            selected_model_id: String::new(),
            download_started: false,
            model_downloading: false,
            model_download_progress: 0.0,
            model_download_error: String::new(),
            model_file_exists: false,
            model_sha_verified: false,
            asr_ready: false,

            mic_level: 0.0,
            mic_speech_ms: 0,
            mic_status: "Speak normally for a moment to confirm your microphone responds."
                .to_string(),
            mic_error: String::new(),

            pressed_key_map: BTreeMap::new(),
            shortcut_confirmed: false,
            shortcut_last_feedback: String::new(),

            practice_text: String::new(),
            practice_word_count: 0,

            external_app_target: None,
            prompt_copied: false,
            notepad_launched: false,
        }
    }
}

impl OnboardingVm {
    /// Restore onboarding progress from persisted [`Config`].
    pub fn from_config(cfg: &Config) -> Self {
        let mut vm = Self {
            current_step: cfg.onboarding_step.clamp(1, ONBOARDING_TOTAL_STEPS),
            skipped_setup: cfg.onboarding_skipped,
            completed: cfg.onboarding_completed,
            ..Default::default()
        };
        if let Some(lang) = cfg.asr.language.as_deref().filter(|l| !l.trim().is_empty()) {
            vm.selected_language = lang.trim().to_ascii_lowercase();
        }
        for step in 1..=ONBOARDING_TOTAL_STEPS {
            if let Some(&status) = cfg.onboarding_steps.get(&step.to_string()) {
                vm.set_step_status(step, status);
            }
        }
        vm.shortcut_confirmed = vm.step_status(4) == OnboardingStepStatus::Done;
        vm
    }

    /// Persist current onboarding state back into [`Config`].
    pub fn apply_to_config(&self, cfg: &mut Config) {
        cfg.onboarding_step = self.current_step.clamp(1, ONBOARDING_TOTAL_STEPS);
        cfg.onboarding_skipped = self.skipped_setup;
        cfg.onboarding_completed = self.completed;
        let mut map = BTreeMap::new();
        for step in 1..=ONBOARDING_TOTAL_STEPS {
            map.insert(step.to_string(), self.step_status(step));
        }
        cfg.onboarding_steps = map;
    }

    pub fn step_status(&self, step: u8) -> OnboardingStepStatus {
        let idx = step.clamp(1, ONBOARDING_TOTAL_STEPS) as usize - 1;
        self.steps[idx]
    }

    fn set_step_status(&mut self, step: u8, status: OnboardingStepStatus) {
        let idx = step.clamp(1, ONBOARDING_TOTAL_STEPS) as usize - 1;
        self.steps[idx] = status;
    }

    /// Real count of steps marked `Done` (`0..=7`).
    pub fn completed_steps_count(&self) -> usize {
        self.steps
            .iter()
            .filter(|&&s| s == OnboardingStepStatus::Done)
            .count()
    }

    /// Whether Home should display the unfinished-setup resume banner.
    pub fn should_show_resume_banner(&self) -> bool {
        !self.completed && (self.skipped_setup || self.completed_steps_count() < 6)
    }

    /// Whether startup should auto-open the full-window Onboarding takeover.
    ///
    /// Returns `false` when the user has already completed OR skipped setup (so skipping
    /// setup and restarting with 0 history items lands on Home with the resume banner).
    pub fn should_auto_open_on_start(total_history: usize, cfg: &Config) -> bool {
        total_history == 0 && !cfg.onboarding_completed && !cfg.onboarding_skipped
    }

    /// Navigate to a specific step (e.g. from resume or summary). Clamped to `1..=7`.
    pub fn go_to_step(&mut self, step: u8) {
        let next = step.clamp(1, ONBOARDING_TOTAL_STEPS);
        if self.current_step == 4 && next != 4 {
            self.clear_pressed_keys();
        }
        if self.current_step == 3 && next != 3 {
            self.mic_level = 0.0;
        }
        self.current_step = next;
    }

    /// Go back one step (`Alt+Left` or Back button).
    pub fn back(&mut self) -> bool {
        if self.current_step <= 1 {
            return false;
        }
        self.go_to_step(self.current_step - 1);
        true
    }

    /// Whether the primary Continue button is allowed to advance from the current step.
    pub fn can_continue(&self) -> bool {
        match self.current_step {
            1 => true,
            2 => self.download_started || self.step_status(2) == OnboardingStepStatus::Done,
            3 => self.step_status(3) == OnboardingStepStatus::Done,
            4 => self.step_status(4) == OnboardingStepStatus::Done,
            5 => self.step_status(5) == OnboardingStepStatus::Done,
            6 => matches!(
                self.step_status(6),
                OnboardingStepStatus::Done | OnboardingStepStatus::Skipped
            ),
            7 => true,
            _ => false,
        }
    }

    /// Whether the current step exposes the optional "Skip this step" action.
    pub fn can_skip_current_step(&self) -> bool {
        self.current_step == 6
    }

    /// Human-readable helper explaining why Continue is currently disabled (or empty when enabled).
    pub fn continue_helper_text(&self) -> &'static str {
        if self.can_continue() {
            return "";
        }
        match self.current_step {
            2 => {
                if !self.model_download_error.is_empty() {
                    "Model download failed. Retry download to continue."
                } else {
                    "Start downloading a speech model to continue."
                }
            }
            3 => "Speak into your microphone for a moment until it detects your voice.",
            4 => "Press and hold your dictation shortcut to verify it works.",
            5 => {
                if !self.asr_ready {
                    "Waiting for your speech model to finish downloading before practicing."
                } else {
                    "Hold your shortcut and dictate at least one word to continue."
                }
            }
            6 => "Dictate into another app like Notepad, or skip this step for later.",
            _ => "",
        }
    }

    /// Handle Continue / Enter press.
    ///
    /// Returns `true` if the step advanced or setup finished.
    /// NEVER marks steps 2–6 `Done` — only Step 1 (Welcome) and Step 7 (Done summary).
    pub fn continue_step(&mut self) -> bool {
        if !self.can_continue() {
            return false;
        }
        match self.current_step {
            1 => {
                self.set_step_status(1, OnboardingStepStatus::Done);
                self.go_to_step(2);
                true
            }
            2..=6 => {
                self.go_to_step(self.current_step + 1);
                true
            }
            7 => {
                self.set_step_status(7, OnboardingStepStatus::Done);
                let all_core_done =
                    (1..=6).all(|s| self.step_status(s) == OnboardingStepStatus::Done);
                self.completed = all_core_done;
                self.skipped_setup = !all_core_done;
                true
            }
            _ => false,
        }
    }

    /// Skip the current optional step (Step 6 only), recording `Skipped` honestly.
    pub fn skip_current_step(&mut self) -> bool {
        if !self.can_skip_current_step() {
            return false;
        }
        if self.step_status(6) != OnboardingStepStatus::Done {
            self.set_step_status(6, OnboardingStepStatus::Skipped);
        }
        self.go_to_step(7);
        true
    }

    /// Skip overall setup from the top-right button. Preserves `current_step` and all real
    /// per-step statuses so the app resumes where the user left off.
    pub fn skip_setup(&mut self) {
        self.skipped_setup = true;
        self.completed = false;
        self.clear_pressed_keys();
        self.mic_level = 0.0;
    }

    // --- Step 2: Language & Model ---

    pub fn select_language(&mut self, lang_code: &str, catalog: &ModelCatalog) {
        self.selected_language = lang_code.trim().to_ascii_lowercase();
        if let Some(spec) = recommend_model_for_language(catalog, &self.selected_language) {
            self.selected_model_id = spec.id.clone();
        }
    }

    pub fn on_model_download_started(&mut self, model_id: &str) {
        self.selected_model_id = model_id.to_string();
        self.download_started = true;
        self.model_downloading = true;
        self.model_download_progress = 0.0;
        self.model_download_error.clear();
        self.model_file_exists = false;
        self.model_sha_verified = false;
        // Starting download unlocks Continue, but does NOT mark Step 2 Done.
        self.recompute_step2_status();
    }

    pub fn on_model_download_progress(&mut self, fraction: f32) {
        self.model_downloading = true;
        self.model_download_progress = fraction.clamp(0.0, 1.0);
    }

    pub fn on_model_download_failed(&mut self, reason: impl Into<String>) {
        self.model_downloading = false;
        self.model_download_error = reason.into();
        if self.step_status(2) != OnboardingStepStatus::Done {
            self.download_started = false;
        }
        self.recompute_step2_status();
    }

    /// Update real Step 2 readiness inputs. Step 2 becomes `Done` ONLY when all three are true:
    /// file exists on disk, SHA-256 is verified, and engine reports ready.
    pub fn update_model_readiness(
        &mut self,
        file_exists: bool,
        sha_verified: bool,
        asr_ready: bool,
    ) {
        self.model_file_exists = file_exists;
        self.model_sha_verified = sha_verified;
        self.asr_ready = asr_ready;
        if file_exists && sha_verified {
            self.model_downloading = false;
            self.model_download_progress = 1.0;
            self.model_download_error.clear();
            self.download_started = true;
        }
        self.recompute_step2_status();
    }

    fn recompute_step2_status(&mut self) {
        if self.model_file_exists && self.model_sha_verified && self.asr_ready {
            self.set_step_status(2, OnboardingStepStatus::Done);
        } else if self.step_status(2) == OnboardingStepStatus::Done {
            // If readiness dropped (e.g. model deleted), stop claiming Done.
            self.set_step_status(2, OnboardingStepStatus::Pending);
        }
    }

    // --- Step 3: Microphone RMS ---

    pub fn on_mic_device_changed(&mut self) {
        self.mic_level = 0.0;
        self.mic_speech_ms = 0;
        self.mic_error.clear();
        self.mic_status =
            "Device changed. Speak normally for a moment to confirm audio.".to_string();
        if self.step_status(3) == OnboardingStepStatus::Done {
            self.set_step_status(3, OnboardingStepStatus::Pending);
        }
    }

    pub fn on_mic_error(&mut self, error: impl Into<String>) {
        let msg = error.into();
        self.mic_level = 0.0;
        self.mic_error = msg.clone();
        self.mic_status = msg;
    }

    /// Feed one real RMS frame into Step 3.
    ///
    /// Returns `true` on the transition that newly completes Step 3.
    pub fn on_mic_rms_sample(&mut self, rms: f32, elapsed_ms: u64) -> bool {
        if self.current_step != 3 {
            return false;
        }
        self.mic_error.clear();
        let clamped_rms = rms.max(0.0);
        self.mic_level = (clamped_rms * 5.0).clamp(0.0, 1.0);

        if self.step_status(3) == OnboardingStepStatus::Done {
            return false;
        }

        if clamped_rms >= MIC_RMS_THRESHOLD {
            let delta = elapsed_ms.min(MIC_MAX_FRAME_DELTA_MS);
            self.mic_speech_ms = self.mic_speech_ms.saturating_add(delta);
            if self.mic_speech_ms >= MIC_SPEECH_REQUIRED_MS {
                self.set_step_status(3, OnboardingStepStatus::Done);
                self.mic_status = format!(
                    "Microphone verified ({} ms of speech detected).",
                    self.mic_speech_ms
                );
                return true;
            }
            self.mic_status = format!(
                "Listening… {} / {} ms detected.",
                self.mic_speech_ms, MIC_SPEECH_REQUIRED_MS
            );
        } else {
            self.mic_status =
                "Speak normally for a moment to confirm your microphone responds.".to_string();
        }
        false
    }

    // --- Step 4: Physical keycaps & global hotkey ---

    pub fn on_key_state(&mut self, ev: &KeyStateEvent) {
        if self.current_step != 4 {
            return;
        }
        let code = ev.vk_code.unwrap_or(0);
        let label = ev.key_label.trim().to_ascii_lowercase();
        if label.is_empty() {
            return;
        }
        if ev.pressed {
            self.pressed_key_map.entry(label).or_default().insert(code);
        } else if let Some(codes) = self.pressed_key_map.get_mut(&label) {
            codes.remove(&code);
            if codes.is_empty() {
                self.pressed_key_map.remove(&label);
            }
        }
    }

    pub fn clear_pressed_keys(&mut self) {
        self.pressed_key_map.clear();
    }

    /// Returns whether the given display keycap label (e.g. `"Ctrl"`, `"Win"`) is currently pressed.
    pub fn is_keycap_pressed(&self, keycap_label: &str) -> bool {
        let norm = keycap_label.trim().to_ascii_lowercase();
        self.pressed_key_map
            .get(&norm)
            .is_some_and(|codes| !codes.is_empty())
    }

    /// Returns all currently pressed canonical keycap labels (lowercased).
    pub fn pressed_keycaps(&self) -> Vec<String> {
        self.pressed_key_map.keys().cloned().collect()
    }

    /// Changing the shortcut preset clears confirmation so the user tests the new shortcut.
    pub fn on_shortcut_preset_changed(&mut self) {
        self.clear_pressed_keys();
        self.shortcut_confirmed = false;
        self.shortcut_last_feedback = "Hold your new shortcut once to verify it works.".to_string();
        if self.step_status(4) == OnboardingStepStatus::Done {
            self.set_step_status(4, OnboardingStepStatus::Pending);
        }
    }

    /// Handle a real hotkey event from the global keyboard hook.
    ///
    /// Returns `true` when Step 4 transitions to `Done`.
    pub fn on_hotkey_event(&mut self, ev: HotkeyEvent) -> bool {
        if self.current_step != 4 {
            return false;
        }
        let triggered = matches!(
            ev,
            HotkeyEvent::Pressed(HotkeyKind::PushToTalk | HotkeyKind::HandsFree)
                | HotkeyEvent::DoubleTapped(HotkeyKind::PushToTalk | HotkeyKind::HandsFree)
        );
        if !triggered {
            return false;
        }
        let was_done = self.step_status(4) == OnboardingStepStatus::Done;
        self.shortcut_confirmed = true;
        self.shortcut_last_feedback = "Shortcut detected by global keyboard hook.".to_string();
        self.set_step_status(4, OnboardingStepStatus::Done);
        !was_done
    }

    // --- Step 5: Practice ---

    /// Handle a real final transcription event.
    ///
    /// Requires: currently on Step 5, `asr_ready == true`, and ≥1 word in `final_text`.
    pub fn on_transcription_final(&mut self, final_text: &str) -> bool {
        if self.current_step != 5 || !self.asr_ready {
            return false;
        }
        let trimmed = final_text.trim();
        let words = count_words(trimmed);
        if words == 0 {
            return false;
        }
        if !self.practice_text.is_empty() {
            self.practice_text.push(' ');
        }
        self.practice_text.push_str(trimmed);
        self.practice_word_count = count_words(&self.practice_text);
        let was_done = self.step_status(5) == OnboardingStepStatus::Done;
        self.set_step_status(5, OnboardingStepStatus::Done);
        !was_done
    }

    // --- Step 6: External app ---

    /// Recording that the sample prompt was copied NEVER completes Step 6.
    pub fn on_sample_prompt_copied(&mut self) {
        self.prompt_copied = true;
    }

    /// Recording that Notepad was launched NEVER completes Step 6.
    pub fn on_notepad_launched(&mut self) {
        self.notepad_launched = true;
    }

    /// Handle a real insertion outcome event from the platform inserter.
    ///
    /// Completes Step 6 ONLY when:
    /// - `current_step == 6`
    /// - `outcome` is `Pasted` or `Typed` (NOT `ClipboardOnly` or `Failed`)
    /// - foreground target process is known and is NOT `agam.exe` / `self_pid`.
    pub fn on_injection_event(&mut self, ev: &InsertionEvent, self_pid: u32) -> bool {
        if self.current_step != 6 {
            return false;
        }
        if !matches!(ev.outcome, PasteOutcome::Pasted | PasteOutcome::Typed) {
            return false;
        }
        if is_agam_process(ev.target_process.as_deref(), ev.target_pid, self_pid) {
            return false;
        }
        self.external_app_target = ev.target_process.clone();
        let was_done = self.step_status(6) == OnboardingStepStatus::Done;
        self.set_step_status(6, OnboardingStepStatus::Done);
        !was_done
    }

    // --- Step 7: Summary ---

    pub fn summaries(&self) -> Vec<OnboardingStepSummary> {
        let model_detail = match self.step_status(2) {
            OnboardingStepStatus::Done => "Installed, verified, and ready".to_string(),
            _ if self.model_downloading => {
                format!("Downloading ({:.0}%)", self.model_download_progress * 100.0)
            }
            _ => "Finish later in Settings → Models".to_string(),
        };
        let ext_detail = match self.step_status(6) {
            OnboardingStepStatus::Done => self
                .external_app_target
                .as_deref()
                .map(|p| format!("Inserted into {p}"))
                .unwrap_or_else(|| "Verified in another app".to_string()),
            OnboardingStepStatus::Skipped => "Skipped — finish later".to_string(),
            OnboardingStepStatus::Pending => "Not tested yet".to_string(),
        };

        vec![
            OnboardingStepSummary {
                step: 1,
                title: "Welcome".into(),
                status: self.step_status(1),
                detail: "Started".into(),
            },
            OnboardingStepSummary {
                step: 2,
                title: "Language & model".into(),
                status: self.step_status(2),
                detail: model_detail,
            },
            OnboardingStepSummary {
                step: 3,
                title: "Microphone".into(),
                status: self.step_status(3),
                detail: if self.step_status(3) == OnboardingStepStatus::Done {
                    format!("{} ms voice detected", self.mic_speech_ms)
                } else {
                    "Finish later".into()
                },
            },
            OnboardingStepSummary {
                step: 4,
                title: "Shortcut".into(),
                status: self.step_status(4),
                detail: if self.step_status(4) == OnboardingStepStatus::Done {
                    "Global hook verified".into()
                } else {
                    "Finish later".into()
                },
            },
            OnboardingStepSummary {
                step: 5,
                title: "Practice".into(),
                status: self.step_status(5),
                detail: if self.step_status(5) == OnboardingStepStatus::Done {
                    format!("{} words dictated", self.practice_word_count)
                } else {
                    "Finish later".into()
                },
            },
            OnboardingStepSummary {
                step: 6,
                title: "Another app".into(),
                status: self.step_status(6),
                detail: ext_detail,
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_catalog() -> ModelCatalog {
        ModelCatalog::embedded().expect("embedded catalog")
    }

    #[test]
    fn clicking_continue_never_completes_steps_2_through_6() {
        let mut vm = OnboardingVm::default();
        assert_eq!(vm.current_step, 1);
        assert!(vm.can_continue());
        assert!(vm.continue_step());
        assert_eq!(vm.step_status(1), OnboardingStepStatus::Done);
        assert_eq!(vm.current_step, 2);

        // Steps 2..=6 reject Continue until their real conditions are met.
        for step in 2..=6 {
            vm.go_to_step(step);
            assert!(
                !vm.can_continue(),
                "step {step} should not allow Continue before real precondition"
            );
            assert!(!vm.continue_step(), "step {step} continue_step must fail");
            assert_eq!(vm.step_status(step), OnboardingStepStatus::Pending);
        }
    }

    #[test]
    fn step2_allows_advance_when_download_started_but_done_only_when_verified_and_ready() {
        let mut vm = OnboardingVm::default();
        vm.go_to_step(2);

        vm.on_model_download_started("whisper-base");
        assert!(vm.can_continue(), "download started unlocks Continue");
        assert_eq!(
            vm.step_status(2),
            OnboardingStepStatus::Pending,
            "starting download must NOT mark step 2 done"
        );

        // File exists alone is not enough.
        vm.update_model_readiness(true, false, false);
        assert_eq!(vm.step_status(2), OnboardingStepStatus::Pending);

        // File exists + SHA verified without engine ready is still not enough.
        vm.update_model_readiness(true, true, false);
        assert_eq!(vm.step_status(2), OnboardingStepStatus::Pending);

        // File exists + engine ready without SHA verified is still not enough.
        vm.update_model_readiness(true, false, true);
        assert_eq!(vm.step_status(2), OnboardingStepStatus::Pending);

        // Only all three together mark Step 2 Done.
        vm.update_model_readiness(true, true, true);
        assert_eq!(vm.step_status(2), OnboardingStepStatus::Done);

        // Failure before completion locks Continue back until retried.
        let mut failed_vm = OnboardingVm::default();
        failed_vm.go_to_step(2);
        failed_vm.on_model_download_started("whisper-base");
        assert!(failed_vm.can_continue());
        failed_vm.on_model_download_failed("network error");
        assert!(!failed_vm.can_continue());
        assert_eq!(failed_vm.step_status(2), OnboardingStepStatus::Pending);
    }

    #[test]
    fn step3_requires_300ms_of_real_speech_above_threshold_and_mic_is_gated() {
        assert!(!should_mic_be_open(false, 6, 3));
        assert!(!should_mic_be_open(true, 0, 3));
        assert!(!should_mic_be_open(true, 6, 2));
        assert!(!should_mic_be_open(true, 6, 4));
        assert!(should_mic_be_open(true, 6, 3));

        let mut vm = OnboardingVm::default();
        vm.go_to_step(3);

        // Silence never advances speech duration.
        assert!(!vm.on_mic_rms_sample(0.002, 100));
        assert!(!vm.on_mic_rms_sample(0.01, 100));
        assert_eq!(vm.mic_speech_ms, 0);
        assert!(!vm.can_continue());

        // Single huge stalled frame is capped at MIC_MAX_FRAME_DELTA_MS (120 ms).
        assert!(!vm.on_mic_rms_sample(0.08, 10_000));
        assert_eq!(vm.mic_speech_ms, MIC_MAX_FRAME_DELTA_MS);
        assert_eq!(vm.step_status(3), OnboardingStepStatus::Pending);

        // Next 100 ms -> 220 ms (still < 300 ms).
        assert!(!vm.on_mic_rms_sample(0.05, 100));
        assert_eq!(vm.mic_speech_ms, 220);
        assert!(!vm.can_continue());

        // Next 80 ms -> 300 ms -> DONE!
        assert!(vm.on_mic_rms_sample(0.05, 80));
        assert_eq!(vm.mic_speech_ms, 300);
        assert_eq!(vm.step_status(3), OnboardingStepStatus::Done);
        assert!(vm.can_continue());

        // Changing mic device resets verification honestly.
        vm.on_mic_device_changed();
        assert_eq!(vm.mic_speech_ms, 0);
        assert_eq!(vm.step_status(3), OnboardingStepStatus::Pending);
    }

    #[test]
    fn step3_ignores_samples_when_not_on_step3() {
        let mut vm = OnboardingVm::default();
        vm.go_to_step(2);
        assert!(!vm.on_mic_rms_sample(0.5, 100));
        assert_eq!(vm.mic_speech_ms, 0);
    }

    #[test]
    fn step4_tracks_physical_keycaps_and_requires_real_hotkey_pressed_event() {
        let mut vm = OnboardingVm::default();
        vm.go_to_step(4);

        // Pressing physical keys lights up keycaps, handles left/right independently,
        // and does NOT complete Step 4 without a real HotkeyEvent from the global hook.
        vm.on_key_state(&KeyStateEvent {
            key_label: "Ctrl".into(),
            pressed: true,
            vk_code: Some(0xA2), // VK_LCONTROL
        });
        vm.on_key_state(&KeyStateEvent {
            key_label: "Ctrl".into(),
            pressed: true,
            vk_code: Some(0xA3), // VK_RCONTROL
        });
        assert!(vm.is_keycap_pressed("Ctrl"));
        vm.on_key_state(&KeyStateEvent {
            key_label: "Ctrl".into(),
            pressed: false,
            vk_code: Some(0xA2),
        });
        assert!(
            vm.is_keycap_pressed("Ctrl"),
            "still lit while Right Ctrl is held"
        );
        vm.on_key_state(&KeyStateEvent {
            key_label: "Ctrl".into(),
            pressed: false,
            vk_code: Some(0xA3),
        });
        assert!(!vm.is_keycap_pressed("Ctrl"));
        assert_eq!(vm.step_status(4), OnboardingStepStatus::Pending);
        assert!(!vm.can_continue());

        // Cancel or Released events do NOT complete Step 4.
        assert!(!vm.on_hotkey_event(HotkeyEvent::Pressed(HotkeyKind::Cancel)));
        assert!(!vm.on_hotkey_event(HotkeyEvent::Released(HotkeyKind::PushToTalk)));
        assert!(!vm.can_continue());

        // Real Pressed(PushToTalk) completes Step 4!
        assert!(vm.on_hotkey_event(HotkeyEvent::Pressed(HotkeyKind::PushToTalk)));
        assert_eq!(vm.step_status(4), OnboardingStepStatus::Done);
        assert!(vm.can_continue());

        // Switching preset clears confirmation so the new shortcut must be tested.
        vm.on_shortcut_preset_changed();
        assert_eq!(vm.step_status(4), OnboardingStepStatus::Pending);
        assert!(!vm.can_continue());
    }

    #[test]
    fn step5_requires_asr_ready_and_at_least_one_transcribed_word() {
        let mut vm = OnboardingVm::default();
        vm.go_to_step(5);

        // Even with non-empty text, fails if ASR is not ready.
        vm.asr_ready = false;
        assert!(!vm.on_transcription_final("hello world"));
        assert_eq!(vm.step_status(5), OnboardingStepStatus::Pending);
        assert!(vm.practice_text.is_empty());

        // Empty / whitespace transcription fails even when ASR is ready.
        vm.asr_ready = true;
        assert!(!vm.on_transcription_final("   "));
        assert_eq!(vm.step_status(5), OnboardingStepStatus::Pending);

        // Real transcription with >=1 word completes Step 5.
        assert!(vm.on_transcription_final("வணக்கம் Agam"));
        assert_eq!(vm.practice_word_count, 2);
        assert_eq!(vm.step_status(5), OnboardingStepStatus::Done);
        assert!(vm.can_continue());
    }

    #[test]
    fn step6_rejects_copy_notepad_launch_clipboard_only_and_agam_exe() {
        let self_pid = 4242;
        let mut vm = OnboardingVm::default();
        vm.go_to_step(6);

        // Copying sample prompt and launching Notepad NEVER complete Step 6.
        vm.on_sample_prompt_copied();
        vm.on_notepad_launched();
        assert_eq!(vm.step_status(6), OnboardingStepStatus::Pending);
        assert!(!vm.can_continue());

        // ClipboardOnly and Failed outcomes do NOT complete Step 6.
        assert!(!vm.on_injection_event(
            &InsertionEvent {
                outcome: PasteOutcome::ClipboardOnly {
                    reason: "not editable".into(),
                },
                target_process: Some("notepad.exe".into()),
                target_pid: Some(9001),
            },
            self_pid,
        ));
        assert!(!vm.on_injection_event(
            &InsertionEvent {
                outcome: PasteOutcome::Failed("sendinput failed".into()),
                target_process: Some("notepad.exe".into()),
                target_pid: Some(9001),
            },
            self_pid,
        ));

        // Injecting into agam.exe (by name OR PID) or unknown process is rejected.
        assert!(!vm.on_injection_event(
            &InsertionEvent {
                outcome: PasteOutcome::Pasted,
                target_process: Some("agam.exe".into()),
                target_pid: Some(9001),
            },
            self_pid,
        ));
        assert!(!vm.on_injection_event(
            &InsertionEvent {
                outcome: PasteOutcome::Typed,
                target_process: Some("AGAM.EXE".into()),
                target_pid: Some(9001),
            },
            self_pid,
        ));
        assert!(!vm.on_injection_event(
            &InsertionEvent {
                outcome: PasteOutcome::Pasted,
                target_process: Some("other.exe".into()),
                target_pid: Some(self_pid),
            },
            self_pid,
        ));
        assert!(!vm.on_injection_event(
            &InsertionEvent {
                outcome: PasteOutcome::Pasted,
                target_process: None,
                target_pid: Some(9001),
            },
            self_pid,
        ));
        assert_eq!(vm.step_status(6), OnboardingStepStatus::Pending);

        // Real injection into notepad.exe succeeds!
        assert!(vm.on_injection_event(
            &InsertionEvent {
                outcome: PasteOutcome::Pasted,
                target_process: Some("notepad.exe".into()),
                target_pid: Some(9001),
            },
            self_pid,
        ));
        assert_eq!(vm.step_status(6), OnboardingStepStatus::Done);
        assert_eq!(vm.external_app_target.as_deref(), Some("notepad.exe"));
        assert!(vm.can_continue());
    }

    #[test]
    fn step6_skip_records_skipped_and_keeps_resume_banner_honest() {
        let mut vm = OnboardingVm::default();
        for s in 1..=5 {
            vm.set_step_status(s, OnboardingStepStatus::Done);
        }
        vm.go_to_step(6);
        assert!(vm.can_skip_current_step());
        assert!(vm.skip_current_step());
        assert_eq!(vm.step_status(6), OnboardingStepStatus::Skipped);
        assert_eq!(vm.current_step, 7);

        // Finishing Step 7 with a skipped step does NOT falsely claim full completion.
        assert!(vm.continue_step());
        assert_eq!(vm.step_status(7), OnboardingStepStatus::Done);
        assert!(!vm.completed);
        assert!(vm.skipped_setup);
        assert!(vm.should_show_resume_banner());
        assert_eq!(vm.completed_steps_count(), 6);
    }

    #[test]
    fn persistence_roundtrip_resumes_exact_step_and_statuses() {
        let mut vm = OnboardingVm::default();
        vm.set_step_status(1, OnboardingStepStatus::Done);
        vm.set_step_status(2, OnboardingStepStatus::Done);
        vm.set_step_status(3, OnboardingStepStatus::Done);
        vm.go_to_step(4);
        vm.skip_setup();

        let mut cfg = Config::default();
        vm.apply_to_config(&mut cfg);
        let dir = std::env::temp_dir().join(format!(
            "agam-onboarding-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");
        cfg.save(&path).expect("save config");

        let reloaded = Config::load(&path).expect("load config");
        let _ = std::fs::remove_dir_all(&dir);
        let restored = OnboardingVm::from_config(&reloaded);
        assert_eq!(restored.current_step, 4);
        assert!(restored.skipped_setup);
        assert!(!restored.completed);
        assert_eq!(restored.step_status(1), OnboardingStepStatus::Done);
        assert_eq!(restored.step_status(2), OnboardingStepStatus::Done);
        assert_eq!(restored.step_status(3), OnboardingStepStatus::Done);
        assert_eq!(restored.step_status(4), OnboardingStepStatus::Pending);
        assert_eq!(restored.completed_steps_count(), 3);
        assert!(restored.should_show_resume_banner());
    }

    #[test]
    fn catalog_language_options_and_recommendations_never_hardcode_ids() {
        let cat = test_catalog();
        let langs = language_options_from_catalog(&cat);
        assert!(langs.iter().any(|l| l.code == "en"));
        assert!(langs.iter().any(|l| l.code == "ta"));
        assert!(langs.iter().any(|l| l.code == "ta-en"));

        let rec_en = recommend_model_for_language(&cat, "en").expect("en model");
        assert_eq!(rec_en.id, "tinyasr-en");
        assert!(!rec_en.experimental);
        assert!(recommended_model_card(rec_en).streaming);

        let rec_ta = recommend_model_for_language(&cat, "ta").expect("ta model");
        assert_eq!(rec_ta.id, "tinyasr-ta");
        assert!(!rec_ta.experimental);
        assert!(recommended_model_card(rec_ta).streaming);

        let rec_ta_en = recommend_model_for_language(&cat, "ta-en").expect("ta-en model");
        assert_eq!(rec_ta_en.id, "tinyasr-ta");
        assert!(!rec_ta_en.experimental);
        assert!(recommended_model_card(rec_ta_en).streaming);

        let rec_hi = recommend_model_for_language(&cat, "hi").expect("hi model");
        assert_eq!(rec_hi.id, "tinyasr-hi");
        assert!(!rec_hi.experimental);
        assert!(recommended_model_card(rec_hi).streaming);

        let card = recommended_model_card(rec_en);
        assert!(!card.id.is_empty());
        assert!(card.on_device);
    }

    #[test]
    fn step7_full_completion_clears_skipped_and_resume_banner() {
        let mut vm = OnboardingVm::default();
        for s in 1..=6 {
            vm.set_step_status(s, OnboardingStepStatus::Done);
        }
        vm.go_to_step(7);
        assert!(vm.continue_step());
        assert_eq!(vm.step_status(7), OnboardingStepStatus::Done);
        assert!(vm.completed);
        assert!(!vm.skipped_setup);
        assert!(!vm.should_show_resume_banner());
        assert_eq!(vm.completed_steps_count(), 7);
    }

    #[test]
    fn skip_setup_prevents_auto_open_takeover_on_restart() {
        let fresh = Config::default();
        assert!(OnboardingVm::should_auto_open_on_start(0, &fresh));
        assert!(!OnboardingVm::should_auto_open_on_start(1, &fresh));

        let mut skipped = Config::default();
        let mut vm = OnboardingVm::default();
        vm.set_step_status(1, OnboardingStepStatus::Done);
        vm.go_to_step(2);
        vm.skip_setup();
        vm.apply_to_config(&mut skipped);

        assert!(!OnboardingVm::should_auto_open_on_start(0, &skipped));
        let restored = OnboardingVm::from_config(&skipped);
        assert!(restored.should_show_resume_banner());
        assert_eq!(restored.current_step, 2);
        assert_eq!(restored.completed_steps_count(), 1);

        let completed = Config {
            onboarding_completed: true,
            ..Default::default()
        };
        assert!(!OnboardingVm::should_auto_open_on_start(0, &completed));
    }
}
