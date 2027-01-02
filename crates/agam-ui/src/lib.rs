//! Agam desktop UI layer built with Slint, `tray-icon`, and `rodio`.

pub mod icons;
pub mod models_vm;
pub mod onboarding_vm;
pub mod overlay_pos;
pub mod sounds;
pub mod tray;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agam_audio::{AudioCapture, CpalCapture};
use agam_core::{
    AgamEvent, AppPaths, BackendKind, Config, DictationMode, DictationState, PasteOutcome, Result,
};
use agam_engine::{EngineCommand, EngineHandle};
use agam_models::{ModelCatalog, ModelManager, ModelStatus};
use agam_platform::{LifecycleEvent, Platform};
use agam_store::{
    DictionaryEntry, HistoryFilter, HistoryRecord, NoteRecord, Store, day_string_from_ms, now_ms,
};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel, Weak};
use tracing::{debug, info, warn};

use crate::icons::TrayVisualState;
use crate::models_vm::{
    DEFAULT_LLM_BACKENDS, ModelDescriptorExtras, SHORTCUT_PRESETS, UiDownloadPhase,
    binding_to_preset_index, build_model_descriptors, compute_wave_bars,
    current_personalized_greeting, default_asr_backends, format_count, format_duration_ms,
    format_short_time_ms, format_shortcut_display, format_time_saved, format_timestamp_ms,
    index_to_retention, map_dictation_state, matches_query, parse_shortcut_keycaps,
    preset_to_binding, retention_to_index,
};
use crate::onboarding_vm::{OnboardingVm, SAMPLE_EXTERNAL_PROMPT};
use crate::sounds::{SoundCue, SoundPlayer};
use crate::tray::{SystemTray, TrayAction};

pub use agam_core;
pub use agam_engine;
pub use agam_models;
pub use agam_platform;
pub use agam_store;

slint::include_modules!();

const OVERLAY_TITLE: &str = "Agam Overlay";
const OVERLAY_LOGICAL_W: f32 = 520.0;
const OVERLAY_LOGICAL_H: f32 = 56.0;
const OVERLAY_WAVE_BARS: usize = 7;
const OVERLAY_DONE_HOLD_MS: u64 = 600;
const OVERLAY_ERROR_MAX_CHARS: usize = 40;
const UNDO_DELETE_WINDOW_SECS: u64 = 6;

/// Select the catalog's recommended non-experimental ASR model ID from the catalog.
fn recommended_asr_model_id(catalog: &ModelCatalog) -> Option<String> {
    catalog
        .recommended_id(agam_models::ModelKind::Asr)
        .map(str::to_string)
}

fn update_download_phase(
    model_phases: &mut HashMap<String, UiDownloadPhase>,
    model_id: &str,
    phase: agam_models::DownloadPhase,
) {
    match phase {
        agam_models::DownloadPhase::Downloading => {
            model_phases.remove(model_id);
        }
        agam_models::DownloadPhase::Verifying => {
            model_phases.insert(model_id.to_string(), UiDownloadPhase::Verifying);
        }
        agam_models::DownloadPhase::Unpacking => {
            model_phases.insert(model_id.to_string(), UiDownloadPhase::Unpacking);
        }
    }
}

thread_local! {
    /// Main-thread hook invoked via `slint::invoke_from_event_loop` whenever engine
    /// state changes or audio levels arrive, syncing dirty-checked tray state and
    /// starting/stopping the recording-only waveform timer with zero idle wakeups.
    static MAIN_THREAD_SYNC: RefCell<Option<Box<dyn Fn()>>> = RefCell::new(None);
}

fn trigger_main_thread_sync() {
    MAIN_THREAD_SYNC.with(|slot| {
        if let Some(cb) = slot.borrow().as_ref() {
            cb();
        }
    });
}

/// Returns the crate version string for smoke checks and diagnostics.
pub fn ui_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Configuration options controlling desktop shell behavior.
#[derive(Debug, Clone)]
pub struct UiConfig {
    pub open_hub_on_start: bool,
    pub enable_tray: bool,
    pub enable_overlay: bool,
    pub asr_backends: Vec<String>,
    pub llm_backends: Vec<String>,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            open_hub_on_start: true,
            enable_tray: true,
            enable_overlay: true,
            asr_backends: default_asr_backends(),
            llm_backends: DEFAULT_LLM_BACKENDS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }
}

/// Shared mutable controller state synchronized across UI callbacks and engine events.
#[derive(Debug, Clone)]
pub struct UiState {
    pub config: Config,
    pub active_asr: String,
    pub active_asr_streaming: bool,
    pub active_llm: String,
    pub active_mic: String,
    pub is_active: bool,
    pub is_recording: bool,
    pub is_processing: bool,
    pub paused: bool,
    pub audio_level: f32,
    pub wave_phase: f32,
    pub processing_dot: i32,
    pub reduce_motion: bool,
    pub suggestions: Vec<(String, String)>,
    pub model_progress: HashMap<String, ModelStatus>,
    pub model_phases: HashMap<String, UiDownloadPhase>,
    pub model_errors: HashMap<String, String>,
    pub mic_tested: bool,
    pub first_dictation_done: bool,
    pub dark_mode: bool,
    pub hydrated_tabs: HashSet<i32>,
    pub playing_clip_id: Option<String>,
    pub pending_delete: Option<(String, u64)>,
    pub delete_gen: u64,
    pub overlay_error_gen: u64,
    pub overlay_done_gen: u64,
    pub onboarding_checked: bool,
    pub onboarding: OnboardingVm,
    pub hub_visible: bool,
    pub mic_probe_cancel: Arc<AtomicBool>,
    pub dict_query: String,
    pub snippet_query: String,
    pub notes_query: String,
    pub meetings_query: String,
    pub step4_listener_cancel: Arc<AtomicBool>,
    pub step6_listener_cancel: Arc<AtomicBool>,
}

impl UiState {
    pub fn from_config(config: Config) -> Self {
        let onboarding = OnboardingVm::from_config(&config);
        let active_asr = config.asr.default.clone();
        let active_asr_streaming = config.asr.streaming_partials
            && ModelCatalog::embedded()
                .ok()
                .and_then(|cat| cat.by_id(&active_asr).map(|spec| spec.streaming))
                .unwrap_or_else(|| active_asr.starts_with("tinyasr-"));
        let active_llm = config.llm.default.clone();
        let active_mic = config
            .audio
            .device
            .clone()
            .unwrap_or_else(|| "System Default".to_string());
        let dark_mode = config.dark_mode;
        let reduce_motion = !overlay_pos::system_animations_enabled();
        let mut hydrated_tabs = HashSet::new();
        hydrated_tabs.insert(0);
        Self {
            config,
            active_asr,
            active_asr_streaming,
            active_llm,
            active_mic,
            is_active: false,
            is_recording: false,
            is_processing: false,
            paused: false,
            audio_level: 0.0,
            wave_phase: 0.0,
            processing_dot: 0,
            reduce_motion,
            suggestions: Vec::new(),
            model_progress: HashMap::new(),
            model_phases: HashMap::new(),
            model_errors: HashMap::new(),
            mic_tested: false,
            first_dictation_done: false,
            dark_mode,
            hydrated_tabs,
            playing_clip_id: None,
            pending_delete: None,
            delete_gen: 0,
            overlay_error_gen: 0,
            overlay_done_gen: 0,
            onboarding_checked: false,
            onboarding,
            hub_visible: false,
            mic_probe_cancel: Arc::new(AtomicBool::new(false)),
            dict_query: String::new(),
            snippet_query: String::new(),
            notes_query: String::new(),
            meetings_query: String::new(),
            step4_listener_cancel: Arc::new(AtomicBool::new(false)),
            step6_listener_cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

/// Dependency bundle passed into [`UiApp::new`].
pub struct UiContext {
    pub ui_config: UiConfig,
    pub app_config: Config,
    pub paths: AppPaths,
    pub engine: EngineHandle,
    pub store: Store,
    pub catalog: ModelCatalog,
    pub model_manager: Option<Arc<ModelManager>>,
    pub platform: Option<Arc<dyn Platform>>,
    pub lifecycle_rx: Option<tokio::sync::broadcast::Receiver<LifecycleEvent>>,
    pub runtime: tokio::runtime::Handle,
}

/// Owns the Slint windows, system tray, sound player, and reactive engine bridge.
pub struct UiApp {
    overlay: OverlayWindow,
    hub: HubWindow,
    sounds: SoundPlayer,
    tray: Option<Rc<std::cell::RefCell<SystemTray>>>,
    state: Arc<Mutex<UiState>>,
    quit_requested: Arc<AtomicBool>,
    ui_config: UiConfig,
    paths: AppPaths,
    engine: EngineHandle,
    store: Store,
    catalog: ModelCatalog,
    model_manager: Option<Arc<ModelManager>>,
    platform: Option<Arc<dyn Platform>>,
    lifecycle_rx: Option<tokio::sync::broadcast::Receiver<LifecycleEvent>>,
    runtime: tokio::runtime::Handle,
}

impl UiApp {
    /// Construct the Slint windows, tray icon, and sound cue player on the main thread.
    pub fn new(ctx: UiContext) -> Result<Self> {
        let overlay = OverlayWindow::new()
            .map_err(|e| agam_core::AgamError::Other(format!("overlay init failed: {e}")))?;
        let hub = HubWindow::new()
            .map_err(|e| agam_core::AgamError::Other(format!("hub init failed: {e}")))?;

        let sounds = SoundPlayer::new(ctx.app_config.audio.sound_cues);
        let state = Arc::new(Mutex::new(UiState::from_config(ctx.app_config.clone())));

        let tray = if ctx.ui_config.enable_tray {
            let active_mic = ctx
                .app_config
                .audio
                .device
                .as_deref()
                .unwrap_or("System Default");
            let shortcut_label = format_shortcut_display(&ctx.app_config.hotkeys.push_to_talk);
            let mic_devices = vec!["System Default".to_string()];
            match SystemTray::new(
                &ctx.ui_config.asr_backends,
                &ctx.app_config.asr.default,
                &ctx.ui_config.llm_backends,
                &ctx.app_config.llm.default,
                &mic_devices,
                active_mic,
                &shortcut_label,
            ) {
                Ok(t) => Some(Rc::new(std::cell::RefCell::new(t))),
                Err(e) => {
                    warn!(error = %e, "system tray unavailable; continuing without tray icon");
                    None
                }
            }
        } else {
            None
        };

        let app = Self {
            overlay,
            hub,
            sounds,
            tray,
            state,
            quit_requested: Arc::new(AtomicBool::new(false)),
            ui_config: ctx.ui_config,
            paths: ctx.paths,
            engine: ctx.engine,
            store: ctx.store,
            catalog: ctx.catalog,
            model_manager: ctx.model_manager,
            platform: ctx.platform,
            lifecycle_rx: ctx.lifecycle_rx,
            runtime: ctx.runtime,
        };

        app.apply_initial_properties();
        app.wire_callbacks();
        Ok(app)
    }

    fn apply_initial_properties(&self) {
        let st = self.state.lock().expect("ui state lock");
        let cfg = &st.config;

        let asr_model = strings_model(&self.ui_config.asr_backends);
        let llm_model = strings_model(&self.ui_config.llm_backends);
        let asr_idx = self
            .ui_config
            .asr_backends
            .iter()
            .position(|b| b == &cfg.asr.default)
            .unwrap_or(0) as i32;
        let llm_idx = self
            .ui_config
            .llm_backends
            .iter()
            .position(|b| b == &cfg.llm.default)
            .unwrap_or(0) as i32;

        self.hub
            .set_greeting(SharedString::from(current_personalized_greeting(
                cfg.user_name.as_deref(),
            )));
        self.hub
            .set_user_name(SharedString::from(cfg.user_name.as_deref().unwrap_or("")));
        self.hub.set_shortcut_presets(strings_model(
            &SHORTCUT_PRESETS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>(),
        ));
        apply_hotkey_keycaps(&self.hub, Some(&self.overlay), &cfg.hotkeys);
        self.hub.set_dark_mode(st.dark_mode);
        self.hub.set_reduce_motion(st.reduce_motion);
        self.overlay.set_reduce_motion(st.reduce_motion);
        self.overlay.set_streaming_enabled(st.active_asr_streaming);
        self.hub.set_app_version(SharedString::from(ui_version()));
        self.hub.set_data_dir(SharedString::from(
            self.paths.data_dir.display().to_string(),
        ));
        self.hub.set_config_path(SharedString::from(
            self.paths.config_file.display().to_string(),
        ));
        self.hub
            .set_active_asr(SharedString::from(&cfg.asr.default));
        self.hub
            .set_active_llm(SharedString::from(&cfg.llm.default));
        self.hub.set_active_mic(SharedString::from(
            cfg.audio.device.as_deref().unwrap_or("System Default"),
        ));
        self.hub.set_asr_backends(asr_model);
        self.hub.set_llm_backends(llm_model);
        self.hub.set_selected_asr_index(asr_idx);
        self.hub.set_selected_llm_index(llm_idx);
        self.hub
            .set_selected_retention_index(retention_to_index(cfg.retention));
        self.hub
            .set_hk_ptt(SharedString::from(&cfg.hotkeys.push_to_talk));
        self.hub
            .set_hk_hands_free(SharedString::from(&cfg.hotkeys.hands_free));
        self.hub
            .set_hk_polish(SharedString::from(&cfg.hotkeys.polish));
        self.hub
            .set_hk_scratchpad(SharedString::from(&cfg.hotkeys.scratchpad));
        self.hub
            .set_hk_cancel(SharedString::from(&cfg.hotkeys.cancel));
        self.hub.set_sound_cues(cfg.audio.sound_cues);
        self.hub.set_launch_at_login(cfg.launch_at_login);

        refresh_keychain_flags(self.platform.as_deref(), &self.hub);
        drop(st);
        sync_onboarding_banner(&self.state, &self.hub);
        sync_onboarding_full(&self.state, &self.catalog, &self.hub);

        self.overlay.set_pill_state(SharedString::from("idle"));
        self.overlay.set_status_text(SharedString::from(""));
        self.overlay.set_show_cancel(false);

        let bar_model = VecModel::from(compute_wave_bars(0.0, 0.0, OVERLAY_WAVE_BARS));
        self.overlay.set_wave_bars(ModelRc::new(bar_model));
    }

    fn wire_callbacks(&self) {
        // Overlay callbacks
        {
            let engine = self.engine.clone();
            let rt = self.runtime.clone();
            self.overlay.on_cancel_clicked(move || {
                let engine = engine.clone();
                rt.spawn(async move {
                    let _ = engine.send(EngineCommand::Cancel).await;
                });
            });
        }
        {
            let hub_weak = self.hub.as_weak();
            let state = Arc::clone(&self.state);
            self.overlay.on_pill_clicked(move || {
                if let Some(hub) = hub_weak.upgrade() {
                    let _ = hub.show();
                    let dark = state.lock().expect("state").dark_mode;
                    let _ = overlay_pos::restore_and_focus_hub("Agam", dark);
                }
            });
        }

        // Dark mode toggle (updates Theme, Win32 DWM title bar, and persists config)
        {
            let state = Arc::clone(&self.state);
            let paths = self.paths.clone();
            let engine = self.engine.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_toggle_dark_mode(move |dark| {
                let cfg = {
                    let mut st = state.lock().expect("state");
                    st.dark_mode = dark;
                    st.config.dark_mode = dark;
                    st.config.clone()
                };
                if let Some(hub) = hub_weak.upgrade() {
                    hub.set_dark_mode(dark);
                    hub.global::<Theme>().set_dark_mode(dark);
                    let styled = overlay_pos::style_hub_window_themed("Agam", dark);
                    debug!(dark, styled, "updated hub title-bar theme");
                }
                persist_settings_immediate(
                    cfg,
                    paths.config_file.clone(),
                    engine.clone(),
                    hub_weak.clone(),
                    &rt,
                    "Appearance saved.",
                );
            });
        }

        // Close-to-tray: clicking X hides Hub unless an explicit quit was requested.
        // Immediately stop gated onboarding mic/hook/insertion listeners when hiding Hub.
        {
            let quit_flag = Arc::clone(&self.quit_requested);
            let state_close = Arc::clone(&self.state);
            let hub_close = self.hub.as_weak();
            self.hub.window().on_close_requested(move || {
                stop_onboarding_listeners(&state_close);
                if quit_flag.load(Ordering::Acquire) {
                    slint::CloseRequestResponse::HideWindow
                } else {
                    if let Some(hub) = hub_close.upgrade() {
                        let _ = hub.hide();
                    }
                    slint::CloseRequestResponse::KeepWindowShown
                }
            });
        }

        // Ctrl+Q explicit quit path (same as Tray -> Quit and LifecycleEvent::ExplicitQuit)
        {
            let quit_flag = Arc::clone(&self.quit_requested);
            let engine = self.engine.clone();
            let rt = self.runtime.clone();
            self.hub.on_quit_requested(move || {
                trigger_explicit_quit(&quit_flag, &engine, &rt);
            });
        }

        // 1-click recommended model download from Home / Onboarding banner (catalog-driven)
        {
            let catalog = self.catalog.clone();
            let mgr = self.model_manager.clone();
            let state = Arc::clone(&self.state);
            let engine = self.engine.clone();
            let hub_weak = self.hub.as_weak();
            let overlay_weak = self.overlay.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_download_recommended_model(move || {
                let Some(model_id) = recommended_asr_model_id(&catalog) else {
                    if let Some(hub) = hub_weak.upgrade() {
                        hub.set_asr_setup_message(SharedString::from(
                            "No recommended speech model in catalog.",
                        ));
                        set_settings_feedback(
                            &hub,
                            "No recommended speech model in catalog.",
                            true,
                        );
                    }
                    return;
                };
                let model_name = catalog
                    .all()
                    .iter()
                    .find(|s| s.id == model_id)
                    .map(|s| s.display_name.clone())
                    .unwrap_or_else(|| model_id.clone());
                let Some(manager) = mgr.clone() else {
                    if let Some(hub) = hub_weak.upgrade() {
                        hub.set_asr_setup_message(SharedString::from("Model manager unavailable."));
                        set_settings_feedback(&hub, "Model manager unavailable.", true);
                    }
                    return;
                };
                // Dedup in-flight click synchronously before spawning HTTP request.
                {
                    let mut st = state.lock().expect("state");
                    if st.model_progress.contains_key(&model_id) {
                        return;
                    }
                    let total = catalog
                        .all()
                        .iter()
                        .find(|s| s.id == model_id)
                        .map(|s| s.size_bytes);
                    st.model_progress.insert(
                        model_id.clone(),
                        ModelStatus::Downloading {
                            downloaded: 0,
                            total,
                        },
                    );
                    st.onboarding.on_model_download_started(&model_id);
                }
                if let Some(hub) = hub_weak.upgrade() {
                    let msg = format!("Downloading {model_name}…");
                    hub.set_model_downloading(true);
                    hub.set_model_download_progress(0.0);
                    hub.set_asr_setup_message(SharedString::from(&msg));
                    mark_model_downloading_on_ui(&hub, &model_id);
                    set_settings_feedback(&hub, msg, false);
                }
                let catalog = catalog.clone();
                let state = Arc::clone(&state);
                let engine = engine.clone();
                let hub_w = hub_weak.clone();
                let ov_w = overlay_weak.clone();
                rt.spawn(async move {
                    refresh_models(&catalog, Some(&manager), &state, &hub_w).await;
                    let seen_ids: Arc<Mutex<HashSet<String>>> = {
                        let mut set = HashSet::new();
                        set.insert(model_id.clone());
                        Arc::new(Mutex::new(set))
                    };
                    let (tx, mut rx) =
                        tokio::sync::mpsc::channel::<agam_models::DownloadProgress>(16);
                    let prog_hub = hub_w.clone();
                    let prog_state = Arc::clone(&state);
                    let prog_cat = catalog.clone();
                    let prog_mgr = Arc::clone(&manager);
                    let seen_prog = Arc::clone(&seen_ids);
                    let progress_task = tokio::spawn(async move {
                        while let Some(p) = rx.recv().await {
                            let frac = p
                                .total
                                .filter(|&t| t > 0)
                                .map(|t| (p.downloaded as f64 / t as f64).clamp(0.0, 1.0) as f32)
                                .unwrap_or(0.0);
                            let (is_new_id, phase_changed) = {
                                let is_new = seen_prog
                                    .lock()
                                    .expect("seen_ids")
                                    .insert(p.model_id.clone());
                                let mut st = prog_state.lock().expect("state");
                                st.model_progress.insert(
                                    p.model_id.clone(),
                                    ModelStatus::Downloading {
                                        downloaded: p.downloaded,
                                        total: p.total,
                                    },
                                );
                                let prev_phase = st.model_phases.get(&p.model_id).copied();
                                update_download_phase(&mut st.model_phases, &p.model_id, p.phase);
                                let new_phase = st.model_phases.get(&p.model_id).copied();
                                st.onboarding.on_model_download_progress(frac);
                                (is_new, prev_phase != new_phase)
                            };
                            let hb = prog_hub.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(hub) = hb.upgrade() {
                                    hub.set_model_download_progress(frac);
                                }
                            });
                            if is_new_id || phase_changed {
                                refresh_models(&prog_cat, Some(&prog_mgr), &prog_state, &prog_hub)
                                    .await;
                            }
                        }
                    });
                    let res = manager.download(&model_id, Some(tx), None).await;
                    let _ = progress_task.await;
                    {
                        let tracked = seen_ids.lock().expect("seen_ids");
                        let mut st = state.lock().expect("state");
                        for id in tracked.iter() {
                            st.model_progress.remove(id);
                            st.model_phases.remove(id);
                        }
                    }
                    refresh_models(&catalog, Some(&manager), &state, &hub_w).await;
                    match res {
                        Ok(_) => {
                            let _ = engine.send(EngineCommand::RefreshModels).await;
                            refresh_engine_readiness(&engine, &state, &hub_w, &ov_w).await;
                            let verified = matches!(
                                manager.status(&model_id).await,
                                Ok(ModelStatus::Installed { .. })
                            );
                            let asr_ok = engine
                                .status()
                                .await
                                .map(|s| s.asr_available)
                                .unwrap_or(false);
                            {
                                let mut st = state.lock().expect("state");
                                st.onboarding
                                    .update_model_readiness(verified, verified, asr_ok);
                            }
                            let hb = hub_w.clone();
                            let st_done = Arc::clone(&state);
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(hub) = hb.upgrade() {
                                    hub.set_model_downloading(false);
                                    hub.set_model_download_progress(1.0);
                                    sync_onboarding_banner(&st_done, &hub);
                                    set_settings_feedback(
                                        &hub,
                                        format!("{model_name} installed and ready."),
                                        false,
                                    );
                                }
                            });
                        }
                        Err(e) => {
                            let msg = format!("Download failed: {e}");
                            state
                                .lock()
                                .expect("state")
                                .onboarding
                                .on_model_download_failed(&msg);
                            let hb = hub_w.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(hub) = hb.upgrade() {
                                    hub.set_model_downloading(false);
                                    hub.set_asr_setup_message(SharedString::from(&msg));
                                    set_settings_feedback(&hub, msg, true);
                                }
                            });
                        }
                    }
                });
            });
        }

        // EngineChip jump straight to Settings -> Engines & Models
        {
            let hub_weak = self.hub.as_weak();
            let catalog = self.catalog.clone();
            let mgr = self.model_manager.clone();
            let state = Arc::clone(&self.state);
            let rt = self.runtime.clone();
            self.hub.on_open_engines(move || {
                if let Some(hub) = hub_weak.upgrade() {
                    hub.set_current_tab(5);
                    hub.set_settings_sub_tab(3); // Models in 7-item Settings sub-nav
                }
                let hub_w = hub_weak.clone();
                let catalog = catalog.clone();
                let mgr = mgr.clone();
                let state = Arc::clone(&state);
                rt.spawn(async move {
                    refresh_models(&catalog, mgr.as_deref(), &state, &hub_w).await;
                });
            });
        }

        // Resume onboarding from Home banner or sidebar "Get Started"
        {
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            self.hub.on_resume_onboarding(move || {
                let step = {
                    let mut st = state.lock().expect("state");
                    st.hub_visible = true;
                    st.onboarding.current_step
                };
                if let Some(hub) = hub_weak.upgrade() {
                    hub.set_onboarding_step(i32::from(step));
                    hub.set_current_tab(6);
                    sync_onboarding_banner(&state, &hub);
                }
            });
        }

        // Clear active `playing` icon when a clip finishes naturally on the audio thread
        {
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            self.sounds.set_on_clip_finished(move |finished_id| {
                let clear_ui = {
                    let mut st = state.lock().expect("state");
                    if st.playing_clip_id.as_deref() == Some(finished_id.as_str()) {
                        st.playing_clip_id = None;
                        true
                    } else {
                        false
                    }
                };
                if clear_ui {
                    let hb = hub_weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hb.upgrade() {
                            set_playing_clip_on_model(&hub, None);
                        }
                    });
                }
            });
        }

        // Toggle dictation
        {
            let state = Arc::clone(&self.state);
            let engine = self.engine.clone();
            let rt = self.runtime.clone();
            self.hub.on_toggle_dictation(move || {
                let is_active = state.lock().expect("state").is_active;
                let engine = engine.clone();
                rt.spawn(async move {
                    let cmd = if is_active {
                        EngineCommand::StopCapture
                    } else {
                        EngineCommand::StartCapture {
                            mode: DictationMode::Dictation,
                        }
                    };
                    let _ = engine.send(cmd).await;
                });
            });
        }

        // Copy text to clipboard
        {
            let hub_weak = self.hub.as_weak();
            self.hub.on_copy_text(move |text| {
                let res = arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text.as_str()));
                if let Some(hub) = hub_weak.upgrade() {
                    let msg = if res.is_ok() {
                        "Copied to clipboard."
                    } else {
                        "Clipboard unavailable."
                    };
                    hub.set_history_status(SharedString::from(msg));
                }
            });
        }

        // Real `rodio` playback of stored PCM16 WAV clip bytes (with Stop toggle)
        {
            let store = self.store.clone();
            let sounds = self.sounds.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_play_audio(move |id| {
                let id_s = id.to_string();
                let already_playing = {
                    let st = state.lock().expect("state");
                    st.playing_clip_id.as_deref() == Some(id_s.as_str())
                };
                if already_playing {
                    sounds.stop_clip();
                    state.lock().expect("state").playing_clip_id = None;
                    if let Some(hub) = hub_weak.upgrade() {
                        set_playing_clip_on_model(&hub, None);
                        hub.set_history_status(SharedString::from("Playback stopped."));
                    }
                    return;
                }

                let store = store.clone();
                let sounds = sounds.clone();
                let state = Arc::clone(&state);
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    let (msg, playing_now) = match store.get_history(id_s.clone(), true).await {
                        Ok(Some(rec)) => match rec.audio_opus {
                            Some(bytes) => match sounds.play_wav_bytes(id_s.clone(), bytes) {
                                Ok(()) => ("Playing recording…".to_string(), Some(id_s)),
                                Err(err) => (err, None),
                            },
                            None => ("No recording stored for this dictation.".to_string(), None),
                        },
                        Ok(None) => ("Dictation record not found.".to_string(), None),
                        Err(e) => (format!("Could not load recording: {e}"), None),
                    };
                    state.lock().expect("state").playing_clip_id = playing_now.clone();
                    let hb = hub_w.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hb.upgrade() {
                            set_playing_clip_on_model(&hub, playing_now.as_deref());
                            hub.set_history_status(SharedString::from(msg));
                        }
                    });
                });
            });
        }

        // Tab change lazily hydrates data on first visit and refreshes active Home tab
        // 0=Home (stats + history feed), 1=Dictionary, 2=Snippets, 3=Notes, 4=Meetings, 5=Settings, 6=Onboarding
        {
            let store = self.store.clone();
            let catalog = self.catalog.clone();
            let mgr = self.model_manager.clone();
            let platform = self.platform.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_tab_changed(move |tab| {
                let first_visit = {
                    let mut st = state.lock().expect("state");
                    // Stop any active microphone probe when leaving Settings/Onboarding.
                    if tab != 5 && tab != 6 {
                        st.mic_probe_cancel.store(true, Ordering::Release);
                    }
                    if tab != 6 {
                        st.step4_listener_cancel.store(true, Ordering::Release);
                        st.step6_listener_cancel.store(true, Ordering::Release);
                        st.onboarding.clear_pressed_keys();
                    }
                    st.hydrated_tabs.insert(tab)
                };
                if !first_visit && tab != 0 {
                    return;
                }
                if tab == 5
                    && let Some(hub) = hub_weak.upgrade()
                {
                    refresh_keychain_flags(platform.as_deref(), &hub);
                }
                let (query, archived) = hub_weak
                    .upgrade()
                    .map(|h| (h.get_history_query().to_string(), h.get_history_archived()))
                    .unwrap_or_default();
                let q_opt = if query.trim().is_empty() {
                    None
                } else {
                    Some(query)
                };
                let hub_w = hub_weak.clone();
                let store = store.clone();
                let catalog = catalog.clone();
                let mgr = mgr.clone();
                let state = Arc::clone(&state);
                rt.spawn(async move {
                    match tab {
                        0 => {
                            refresh_home(&store, &state, &hub_w).await;
                            refresh_history(&store, &state, &hub_w, q_opt, archived).await;
                        }
                        1 | 2 => refresh_dictionary(&store, &state, &hub_w).await,
                        3 => {
                            let q = state.lock().expect("state").notes_query.clone();
                            refresh_notes(&store, &q, &hub_w).await;
                        }
                        4 => {
                            let q = state.lock().expect("state").meetings_query.clone();
                            refresh_meetings(&store, &q, &hub_w).await;
                        }
                        5 => refresh_models(&catalog, mgr.as_deref(), &state, &hub_w).await,
                        _ => {}
                    }
                });
            });
        }

        // History callbacks (merged inside Home view)
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_history_search(move |q| {
                let archived = hub_weak
                    .upgrade()
                    .map(|h| h.get_history_archived())
                    .unwrap_or(false);
                let q_opt = if q.trim().is_empty() {
                    None
                } else {
                    Some(q.to_string())
                };
                let store = store.clone();
                let state = Arc::clone(&state);
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    refresh_history(&store, &state, &hub_w, q_opt, archived).await;
                });
            });
        }
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_history_toggle_archived(move |archived| {
                let query = hub_weak
                    .upgrade()
                    .map(|h| h.get_history_query().to_string())
                    .unwrap_or_default();
                let q_opt = if query.trim().is_empty() {
                    None
                } else {
                    Some(query)
                };
                let store = store.clone();
                let state = Arc::clone(&state);
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    refresh_history(&store, &state, &hub_w, q_opt, archived).await;
                });
            });
        }
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_history_refresh(move || {
                let (query, archived) = hub_weak
                    .upgrade()
                    .map(|h| (h.get_history_query().to_string(), h.get_history_archived()))
                    .unwrap_or_default();
                let q_opt = if query.trim().is_empty() {
                    None
                } else {
                    Some(query)
                };
                let store = store.clone();
                let state = Arc::clone(&state);
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    refresh_history(&store, &state, &hub_w, q_opt, archived).await;
                });
            });
        }
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_history_archive(move |id, archive| {
                let store = store.clone();
                let state = Arc::clone(&state);
                let hub_w = hub_weak.clone();
                let id_s = id.to_string();
                let archived_view = hub_weak
                    .upgrade()
                    .map(|h| h.get_history_archived())
                    .unwrap_or(false);
                let q_opt = hub_weak
                    .upgrade()
                    .map(|h| h.get_history_query().to_string())
                    .filter(|q| !q.trim().is_empty());
                rt.spawn(async move {
                    if let Err(e) = store.set_history_archived(id_s, archive).await {
                        warn!(error = %e, "failed to toggle history archive state");
                    }
                    refresh_history(&store, &state, &hub_w, q_opt, archived_view).await;
                });
            });
        }
        // Soft delete with 6-second Undo toast window
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let sounds = self.sounds.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_history_delete(move |id| {
                let id_s = id.to_string();
                let (prev_to_flush, delete_gen) = {
                    let mut st = state.lock().expect("state");
                    if st.playing_clip_id.as_deref() == Some(id_s.as_str()) {
                        sounds.stop_clip();
                        st.playing_clip_id = None;
                    }
                    st.delete_gen = st.delete_gen.wrapping_add(1);
                    let g = st.delete_gen;
                    let prev = st.pending_delete.replace((id_s.clone(), g));
                    (prev.map(|(pid, _)| pid), g)
                };

                if let Some(hub) = hub_weak.upgrade() {
                    hub.set_undo_visible(true);
                    hub.set_undo_message(SharedString::from("Dictation removed"));
                }

                let (q_opt, archived_view) = hub_weak
                    .upgrade()
                    .map(|h| {
                        let q = h.get_history_query().to_string();
                        (
                            if q.trim().is_empty() { None } else { Some(q) },
                            h.get_history_archived(),
                        )
                    })
                    .unwrap_or((None, false));

                let store_now = store.clone();
                let state_now = Arc::clone(&state);
                let hub_now = hub_weak.clone();
                rt.spawn(async move {
                    if let Some(prev_id) = prev_to_flush
                        && let Err(e) = store_now.delete_history(prev_id).await
                    {
                        warn!(error = %e, "failed to flush previous pending history delete");
                    }
                    refresh_history(&store_now, &state_now, &hub_now, q_opt, archived_view).await;
                });

                let store_later = store.clone();
                let state_later = Arc::clone(&state);
                let hub_later = hub_weak.clone();
                let rt_later = rt.clone();
                Timer::single_shot(Duration::from_secs(UNDO_DELETE_WINDOW_SECS), move || {
                    let commit_id = {
                        let mut st = state_later.lock().expect("state");
                        match st.pending_delete.as_ref() {
                            Some((pid, g)) if *g == delete_gen && pid == &id_s => {
                                st.pending_delete.take().map(|(p, _)| p)
                            }
                            _ => None,
                        }
                    };
                    if let Some(cid) = commit_id {
                        if let Some(hub) = hub_later.upgrade() {
                            hub.set_undo_visible(false);
                        }
                        let st_c = store_later.clone();
                        let state_c = Arc::clone(&state_later);
                        let hb_c = hub_later.clone();
                        rt_later.spawn(async move {
                            if let Err(e) = st_c.delete_history(cid).await {
                                warn!(error = %e, "failed to delete history record");
                            }
                            refresh_home(&st_c, &state_c, &hb_c).await;
                        });
                    }
                });
            });
        }
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_undo_delete(move || {
                let restored = state.lock().expect("state").pending_delete.take().is_some();
                if let Some(hub) = hub_weak.upgrade() {
                    hub.set_undo_visible(false);
                    if restored {
                        hub.set_history_status(SharedString::from("Dictation restored."));
                    }
                }
                if restored {
                    let (q_opt, archived_view) = hub_weak
                        .upgrade()
                        .map(|h| {
                            let q = h.get_history_query().to_string();
                            (
                                if q.trim().is_empty() { None } else { Some(q) },
                                h.get_history_archived(),
                            )
                        })
                        .unwrap_or((None, false));
                    let store = store.clone();
                    let state = Arc::clone(&state);
                    let hub_w = hub_weak.clone();
                    rt.spawn(async move {
                        refresh_history(&store, &state, &hub_w, q_opt, archived_view).await;
                    });
                }
            });
        }
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_dismiss_undo(move || {
                let commit_id = state
                    .lock()
                    .expect("state")
                    .pending_delete
                    .take()
                    .map(|(id, _)| id);
                if let Some(hub) = hub_weak.upgrade() {
                    hub.set_undo_visible(false);
                }
                if let Some(cid) = commit_id {
                    let store = store.clone();
                    let state = Arc::clone(&state);
                    let hub_w = hub_weak.clone();
                    rt.spawn(async move {
                        if let Err(e) = store.delete_history(cid).await {
                            warn!(error = %e, "failed to commit dismissed history delete");
                        }
                        refresh_home(&store, &state, &hub_w).await;
                    });
                }
            });
        }

        // Dictionary & Snippets callbacks
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub
                .on_dict_save(move |phrase, replacement, is_snippet| {
                    let p = phrase.trim().to_string();
                    let r = replacement.trim().to_string();
                    if p.is_empty() || r.is_empty() {
                        set_dict_feedback(
                            &hub_weak,
                            "Both phrase and replacement are required.",
                            true,
                        );
                        return;
                    }
                    let store = store.clone();
                    let state = Arc::clone(&state);
                    let hub_w = hub_weak.clone();
                    rt.spawn(async move {
                        let entry = if is_snippet {
                            DictionaryEntry::snippet(p, r)
                        } else {
                            DictionaryEntry::new(p, r)
                        };
                        let (msg, is_err) = match store.upsert_dictionary(entry).await {
                            Ok(()) => ("Saved entry.", false),
                            Err(e) => {
                                warn!(error = %e, "upsert_dictionary failed");
                                ("Failed to save entry.", true)
                            }
                        };
                        refresh_dictionary(&store, &state, &hub_w).await;
                        set_dict_feedback(&hub_w, msg, is_err);
                    });
                });
        }
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_dict_delete(move |phrase| {
                let p = phrase.to_string();
                let store = store.clone();
                let state = Arc::clone(&state);
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    let (msg, is_err) = match store.delete_dictionary(p).await {
                        Ok(true) => ("Deleted entry.", false),
                        Ok(false) => ("Entry not found.", true),
                        Err(e) => {
                            warn!(error = %e, "delete_dictionary failed");
                            ("Failed to delete entry.", true)
                        }
                    };
                    refresh_dictionary(&store, &state, &hub_w).await;
                    set_dict_feedback(&hub_w, msg, is_err);
                });
            });
        }
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_suggestion_accept(move |phrase, replacement| {
                let p = phrase.to_string();
                let r = replacement.to_string();
                let store = store.clone();
                let state = Arc::clone(&state);
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    let (msg, is_err) = match store
                        .upsert_dictionary(DictionaryEntry::new(p.clone(), r))
                        .await
                    {
                        Ok(()) => {
                            let mut st = state.lock().expect("state");
                            st.suggestions.retain(|(sp, _)| sp != &p);
                            ("Accepted suggestion.", false)
                        }
                        Err(e) => {
                            warn!(error = %e, "accept suggestion failed");
                            ("Failed to save suggestion.", true)
                        }
                    };
                    refresh_dictionary(&store, &state, &hub_w).await;
                    set_dict_feedback(&hub_w, msg, is_err);
                });
            });
        }
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_suggestion_dismiss(move |phrase| {
                let p = phrase.to_string();
                {
                    let mut st = state.lock().expect("state");
                    st.suggestions.retain(|(sp, _)| sp != &p);
                }
                let store = store.clone();
                let state = Arc::clone(&state);
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    refresh_dictionary(&store, &state, &hub_w).await;
                });
            });
        }

        // Notes callbacks
        {
            let hub_weak = self.hub.as_weak();
            self.hub.on_note_new(move || {
                if let Some(hub) = hub_weak.upgrade() {
                    hub.set_selected_note_id(SharedString::from(""));
                    hub.set_note_title(SharedString::from(""));
                    hub.set_note_content(SharedString::from(""));
                    hub.set_note_feedback_error(false);
                    hub.set_note_feedback(SharedString::from("New draft ready."));
                }
            });
        }
        {
            let store = self.store.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_note_select(move |id| {
                let id_s = id.to_string();
                let store = store.clone();
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    match store.get_note(id_s).await {
                        Ok(Some(note)) => {
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(hub) = hub_w.upgrade() {
                                    hub.set_selected_note_id(SharedString::from(&note.id));
                                    hub.set_note_title(SharedString::from(&note.title));
                                    hub.set_note_content(SharedString::from(&note.content));
                                    hub.set_note_feedback_error(false);
                                    hub.set_note_feedback(SharedString::from(""));
                                }
                            });
                        }
                        Ok(None) => {}
                        Err(e) => {
                            warn!(error = %e, "get_note failed");
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(hub) = hub_w.upgrade() {
                                    hub.set_note_feedback_error(true);
                                    hub.set_note_feedback(SharedString::from(
                                        "Could not open note.",
                                    ));
                                }
                            });
                        }
                    }
                });
            });
        }
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_note_save(move |id, title, content| {
                let id_s = id.to_string();
                let title_s = if title.trim().is_empty() {
                    "Untitled Note".to_string()
                } else {
                    title.to_string()
                };
                let content_s = content.to_string();
                let query = state.lock().expect("state").notes_query.clone();
                let store = store.clone();
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    let saved_id = if id_s.is_empty() {
                        store
                            .create_note(NoteRecord::new(title_s, content_s))
                            .await
                            .ok()
                    } else {
                        store
                            .update_note(id_s.clone(), title_s, content_s)
                            .await
                            .ok()
                            .map(|_| id_s)
                    };
                    refresh_notes(&store, &query, &hub_w).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            if let Some(sid) = saved_id {
                                hub.set_selected_note_id(SharedString::from(sid));
                                hub.set_note_feedback_error(false);
                                hub.set_note_feedback(SharedString::from("Saved."));
                            } else {
                                hub.set_note_feedback_error(true);
                                hub.set_note_feedback(SharedString::from("Failed to save note."));
                            }
                        }
                    });
                });
            });
        }
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_note_delete(move |id| {
                let id_s = id.to_string();
                if id_s.is_empty() {
                    return;
                }
                let query = state.lock().expect("state").notes_query.clone();
                let store = store.clone();
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    let res = store.soft_delete_note(id_s).await;
                    refresh_notes(&store, &query, &hub_w).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            match res {
                                Ok(_) => {
                                    hub.set_selected_note_id(SharedString::from(""));
                                    hub.set_note_title(SharedString::from(""));
                                    hub.set_note_content(SharedString::from(""));
                                    hub.set_note_feedback_error(false);
                                    hub.set_note_feedback(SharedString::from("Deleted."));
                                }
                                Err(e) => {
                                    warn!(error = %e, "soft_delete_note failed");
                                    hub.set_note_feedback_error(true);
                                    hub.set_note_feedback(SharedString::from(
                                        "Failed to delete note.",
                                    ));
                                }
                            }
                        }
                    });
                });
            });
        }

        // Dictionary & Snippets refresh/search callbacks
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_dict_refresh(move || {
                if let Some(hub) = hub_weak.upgrade() {
                    let mut st = state.lock().expect("state");
                    st.dict_query = hub.get_dict_query().to_string();
                    st.snippet_query = hub.get_snippet_query().to_string();
                }
                let store = store.clone();
                let state = Arc::clone(&state);
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    refresh_dictionary(&store, &state, &hub_w).await;
                });
            });
        }
        // Notes refresh/search callbacks
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_notes_refresh(move || {
                let query = if let Some(hub) = hub_weak.upgrade() {
                    let q = hub.get_notes_query().to_string();
                    state.lock().expect("state").notes_query = q.clone();
                    q
                } else {
                    state.lock().expect("state").notes_query.clone()
                };
                let store = store.clone();
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    refresh_notes(&store, &query, &hub_w).await;
                });
            });
        }
        // Meetings callbacks
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_meeting_refresh(move || {
                let query = if let Some(hub) = hub_weak.upgrade() {
                    let q = hub.get_meetings_query().to_string();
                    state.lock().expect("state").meetings_query = q.clone();
                    q
                } else {
                    state.lock().expect("state").meetings_query.clone()
                };
                let store = store.clone();
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    refresh_meetings(&store, &query, &hub_w).await;
                });
            });
        }
        {
            let store = self.store.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_meeting_select(move |id| {
                let id_s = id.to_string();
                let store = store.clone();
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    load_meeting_detail(&store, &hub_w, &id_s).await;
                });
            });
        }
        {
            let store = self.store.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub
                .on_meeting_rename_speaker(move |speaker_id, label| {
                    let label_s = label.trim().to_string();
                    if speaker_id < 0 || label_s.is_empty() {
                        return;
                    }
                    let meeting_id = hub_weak
                        .upgrade()
                        .map(|h| h.get_selected_meeting_id().to_string())
                        .unwrap_or_default();
                    let store = store.clone();
                    let hub_w = hub_weak.clone();
                    rt.spawn(async move {
                        let (msg, is_err) =
                            match store.rename_speaker(i64::from(speaker_id), label_s).await {
                                Ok(true) => ("Speaker renamed.", false),
                                Ok(false) => ("Speaker not found.", true),
                                Err(_) => ("Failed to rename speaker.", true),
                            };
                        if !meeting_id.is_empty() {
                            load_meeting_detail(&store, &hub_w, &meeting_id).await;
                        }
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(hub) = hub_w.upgrade() {
                                hub.set_meeting_feedback_error(is_err);
                                hub.set_meeting_feedback(SharedString::from(msg));
                            }
                        });
                    });
                });
        }
        {
            let store = self.store.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_meeting_copy(move |id| {
                let id_s = id.to_string();
                let store = store.clone();
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    let (msg, is_err) = copy_meeting_to_clipboard(&store, &id_s).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            hub.set_meeting_feedback_error(is_err);
                            hub.set_meeting_feedback(SharedString::from(msg));
                        }
                    });
                });
            });
        }
        {
            let store = self.store.clone();
            let paths = self.paths.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_meeting_export(move |id| {
                let id_s = id.to_string();
                let store = store.clone();
                let export_dir = paths.data_dir.join("exports");
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    let (msg, is_err) = export_meeting_markdown(&store, &id_s, &export_dir).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            hub.set_meeting_feedback_error(is_err);
                            hub.set_meeting_feedback(SharedString::from(msg));
                        }
                    });
                });
            });
        }
        {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_meeting_delete(move |id| {
                let id_s = id.to_string();
                if id_s.is_empty() {
                    return;
                }
                let query = state.lock().expect("state").meetings_query.clone();
                let store = store.clone();
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    let (msg, is_err, clear_sel) = match store.delete_meeting(&id_s).await {
                        Ok(true) => ("Meeting deleted.", false, true),
                        Ok(false) => ("Meeting not found.", true, false),
                        Err(e) => {
                            warn!(error = %e, "delete_meeting failed");
                            ("Failed to delete meeting.", true, false)
                        }
                    };
                    refresh_meetings(&store, &query, &hub_w).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            if clear_sel && hub.get_selected_meeting_id().as_str() == id_s {
                                hub.set_selected_meeting_id(SharedString::from(""));
                                hub.set_selected_meeting_title(SharedString::from(""));
                                hub.set_selected_meeting_summary(SharedString::from(""));
                                hub.set_meeting_speakers(ModelRc::new(VecModel::default()));
                                hub.set_meeting_segments(ModelRc::new(VecModel::default()));
                            }
                            hub.set_meeting_feedback_error(is_err);
                            hub.set_meeting_feedback(SharedString::from(msg));
                        }
                    });
                });
            });
        }

        // Settings callbacks
        {
            let engine = self.engine.clone();
            let catalog = self.catalog.clone();
            let mgr = self.model_manager.clone();
            let state = Arc::clone(&self.state);
            let paths = self.paths.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_select_asr_backend(move |id| {
                let id_s = id.to_string();
                let cfg = {
                    let mut st = state.lock().expect("state");
                    st.active_asr = id_s.clone();
                    st.config.asr.default = id_s.clone();
                    st.config.clone()
                };
                if let Some(hub) = hub_weak.upgrade() {
                    hub.set_active_asr(SharedString::from(&id_s));
                }
                let engine = engine.clone();
                let catalog = catalog.clone();
                let mgr = mgr.clone();
                let state = Arc::clone(&state);
                let path = paths.config_file.clone();
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    let _ = engine
                        .send(EngineCommand::SwitchAsrBackend { id: id_s })
                        .await;
                    let (msg, is_err) = match cfg.save(&path) {
                        Ok(()) => ("Saved", false),
                        Err(e) => {
                            warn!(error = %e, "failed to save active ASR backend");
                            ("Could not save active model.", true)
                        }
                    };
                    refresh_models(&catalog, mgr.as_deref(), &state, &hub_w).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            hub.set_settings_save_status(SharedString::from(if is_err {
                                ""
                            } else {
                                msg
                            }));
                            if is_err {
                                set_settings_feedback(&hub, msg, true);
                            }
                        }
                    });
                });
            });
        }
        {
            let engine = self.engine.clone();
            let state = Arc::clone(&self.state);
            let paths = self.paths.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_select_llm_backend(move |id| {
                let id_s = id.to_string();
                let cfg = {
                    let mut st = state.lock().expect("state");
                    st.active_llm = id_s.clone();
                    st.config.llm.default = id_s.clone();
                    st.config.clone()
                };
                if let Some(hub) = hub_weak.upgrade() {
                    hub.set_active_llm(SharedString::from(&id_s));
                }
                let engine = engine.clone();
                let path = paths.config_file.clone();
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    let _ = engine
                        .send(EngineCommand::SwitchLlmBackend { id: id_s })
                        .await;
                    let (msg, is_err) = match cfg.save(&path) {
                        Ok(()) => ("Saved", false),
                        Err(e) => {
                            warn!(error = %e, "failed to save LLM backend");
                            ("Could not save refiner setting.", true)
                        }
                    };
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            hub.set_settings_save_status(SharedString::from(if is_err {
                                ""
                            } else {
                                msg
                            }));
                            if is_err {
                                set_settings_feedback(&hub, msg, true);
                            }
                        }
                    });
                });
            });
        }
        {
            let state = Arc::clone(&self.state);
            let paths = self.paths.clone();
            let engine = self.engine.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_select_mic_device(move |dev| {
                let cfg = {
                    let mut st = state.lock().expect("state");
                    st.config.audio.device = if dev == "System Default" {
                        None
                    } else {
                        Some(dev.to_string())
                    };
                    st.active_mic = dev.to_string();
                    st.onboarding.on_mic_device_changed();
                    st.config.clone()
                };
                if let Some(hub) = hub_weak.upgrade() {
                    hub.set_active_mic(dev);
                }
                persist_settings_immediate(
                    cfg,
                    paths.config_file.clone(),
                    engine.clone(),
                    hub_weak.clone(),
                    &rt,
                    "Saved",
                );
            });
        }
        {
            let state = Arc::clone(&self.state);
            let paths = self.paths.clone();
            let engine = self.engine.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_select_retention(move |idx| {
                let cfg = {
                    let mut st = state.lock().expect("state");
                    st.config.retention = index_to_retention(idx);
                    st.config.clone()
                };
                persist_settings_immediate(
                    cfg,
                    paths.config_file.clone(),
                    engine.clone(),
                    hub_weak.clone(),
                    &rt,
                    "Saved",
                );
            });
        }
        {
            let state = Arc::clone(&self.state);
            let paths = self.paths.clone();
            let engine = self.engine.clone();
            let hub_weak = self.hub.as_weak();
            let overlay_weak = self.overlay.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_select_shortcut_preset(move |idx| {
                let Some(binding) = preset_to_binding(idx) else {
                    return;
                };
                let cfg = {
                    let mut st = state.lock().expect("state");
                    let old_ptt = st.config.hotkeys.push_to_talk.clone();
                    st.config.hotkeys.push_to_talk = binding.to_string();
                    let old_hf_default = format!("{old_ptt} double-tap");
                    if st
                        .config
                        .hotkeys
                        .hands_free
                        .eq_ignore_ascii_case(&old_hf_default)
                    {
                        st.config.hotkeys.hands_free = format!("{binding} double-tap");
                    }
                    st.onboarding.on_shortcut_preset_changed();
                    if let Some(hub) = hub_weak.upgrade() {
                        hub.set_hk_ptt(SharedString::from(binding));
                        hub.set_hk_hands_free(SharedString::from(&st.config.hotkeys.hands_free));
                        apply_hotkey_keycaps(
                            &hub,
                            overlay_weak.upgrade().as_ref(),
                            &st.config.hotkeys,
                        );
                    }
                    st.config.clone()
                };
                let path = paths.config_file.clone();
                let engine = engine.clone();
                let hub_w = hub_weak.clone();
                let label = format_shortcut_display(binding);
                rt.spawn(async move {
                    let (msg, is_err) = match cfg.save(&path) {
                        Ok(()) => {
                            let _ = engine
                                .send(EngineCommand::ReloadConfig(Box::new(cfg)))
                                .await;
                            (format!("Push-to-talk set to {label}."), false)
                        }
                        Err(e) => (format!("Failed to save shortcut: {e}"), true),
                    };
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            hub.set_settings_save_status(SharedString::from(if is_err {
                                ""
                            } else {
                                "Saved"
                            }));
                            set_settings_feedback(&hub, msg, is_err);
                        }
                    });
                });
            });
        }
        {
            let state = Arc::clone(&self.state);
            let paths = self.paths.clone();
            let engine = self.engine.clone();
            let sounds = self.sounds.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_toggle_sound_cues(move |enabled| {
                sounds.set_enabled(enabled);
                let cfg = {
                    let mut st = state.lock().expect("state");
                    st.config.audio.sound_cues = enabled;
                    st.config.clone()
                };
                persist_settings_immediate(
                    cfg,
                    paths.config_file.clone(),
                    engine.clone(),
                    hub_weak.clone(),
                    &rt,
                    "Saved",
                );
            });
        }
        {
            let state = Arc::clone(&self.state);
            let paths = self.paths.clone();
            let engine = self.engine.clone();
            let platform = self.platform.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_toggle_autostart(move |enabled| {
                let cfg = {
                    let mut st = state.lock().expect("state");
                    st.config.launch_at_login = enabled;
                    st.config.clone()
                };
                if let Some(plat) = &platform
                    && let Err(e) = plat.autostart().set_enabled(enabled)
                {
                    warn!(error = %e, "autostart update failed");
                    if let Some(hub) = hub_weak.upgrade() {
                        set_settings_feedback(
                            &hub,
                            "Could not update launch-at-login setting.",
                            true,
                        );
                    }
                    return;
                }
                persist_settings_immediate(
                    cfg,
                    paths.config_file.clone(),
                    engine.clone(),
                    hub_weak.clone(),
                    &rt,
                    "Saved",
                );
            });
        }
        {
            let platform = self.platform.clone();
            let hub_weak = self.hub.as_weak();
            self.hub.on_save_secret(move |key, val| {
                let v = val.trim();
                if v.is_empty() {
                    return;
                }
                let (msg, is_err) = match platform.as_ref() {
                    Some(plat) => match plat.keychain().set_secret(key.as_str(), v) {
                        Ok(()) => (format!("Saved '{key}' in OS keychain."), false),
                        Err(e) => (format!("Keychain error: {e}"), true),
                    },
                    None => ("OS keychain unavailable in this mode.".into(), true),
                };
                if let Some(hub) = hub_weak.upgrade() {
                    refresh_keychain_flags(platform.as_deref(), &hub);
                    set_settings_feedback(&hub, msg, is_err);
                }
            });
        }
        {
            let platform = self.platform.clone();
            let hub_weak = self.hub.as_weak();
            self.hub.on_remove_secret(move |key| {
                let (msg, is_err) = match platform.as_ref() {
                    Some(plat) => match plat.keychain().delete_secret(key.as_str()) {
                        Ok(()) => (format!("Removed '{key}' from OS keychain."), false),
                        Err(e) => (format!("Keychain error: {e}"), true),
                    },
                    None => ("OS keychain unavailable in this mode.".into(), true),
                };
                if let Some(hub) = hub_weak.upgrade() {
                    refresh_keychain_flags(platform.as_deref(), &hub);
                    set_settings_feedback(&hub, msg, is_err);
                }
            });
        }
        {
            let catalog = self.catalog.clone();
            let mgr = self.model_manager.clone();
            let state = Arc::clone(&self.state);
            let engine = self.engine.clone();
            let hub_weak = self.hub.as_weak();
            let overlay_weak = self.overlay.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_download_model(move |id| {
                start_model_download(
                    id.to_string(),
                    &catalog,
                    mgr.clone(),
                    &state,
                    &engine,
                    &hub_weak,
                    &overlay_weak,
                    &rt,
                );
            });
        }
        {
            let catalog = self.catalog.clone();
            let mgr = self.model_manager.clone();
            let state = Arc::clone(&self.state);
            let engine = self.engine.clone();
            let hub_weak = self.hub.as_weak();
            let overlay_weak = self.overlay.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_model_retry(move |id| {
                let model_id = id.to_string();
                {
                    let mut st = state.lock().expect("state");
                    st.model_errors.remove(&model_id);
                }
                start_model_download(
                    model_id,
                    &catalog,
                    mgr.clone(),
                    &state,
                    &engine,
                    &hub_weak,
                    &overlay_weak,
                    &rt,
                );
            });
        }
        {
            let catalog = self.catalog.clone();
            let mgr = self.model_manager.clone();
            let state = Arc::clone(&self.state);
            let paths = self.paths.clone();
            let engine = self.engine.clone();
            let hub_weak = self.hub.as_weak();
            let overlay_weak = self.overlay.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_model_activate(move |id| {
                let model_id = id.to_string();
                let cfg = {
                    let mut st = state.lock().expect("state");
                    st.active_asr = model_id.clone();
                    st.config.asr.default = model_id.clone();
                    st.config.clone()
                };
                let catalog = catalog.clone();
                let mgr = mgr.clone();
                let state = Arc::clone(&state);
                let engine = engine.clone();
                let path = paths.config_file.clone();
                let hub_w = hub_weak.clone();
                let ov_w = overlay_weak.clone();
                rt.spawn(async move {
                    let _ = engine
                        .send(EngineCommand::SwitchAsrBackend {
                            id: model_id.clone(),
                        })
                        .await;
                    let (msg, is_err) = match cfg.save(&path) {
                        Ok(()) => (format!("Activated '{model_id}'."), false),
                        Err(e) => (format!("Failed to save active model: {e}"), true),
                    };
                    refresh_models(&catalog, mgr.as_deref(), &state, &hub_w).await;
                    refresh_engine_readiness(&engine, &state, &hub_w, &ov_w).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            hub.set_settings_save_status(SharedString::from(if is_err {
                                ""
                            } else {
                                "Saved"
                            }));
                            set_settings_feedback(&hub, msg, is_err);
                        }
                    });
                });
            });
        }
        {
            let catalog = self.catalog.clone();
            let mgr = self.model_manager.clone();
            let state = Arc::clone(&self.state);
            let engine = self.engine.clone();
            let hub_weak = self.hub.as_weak();
            let overlay_weak = self.overlay.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_model_delete(move |id| {
                let Some(manager) = mgr.clone() else {
                    if let Some(hub) = hub_weak.upgrade() {
                        set_settings_feedback(&hub, "Model manager unavailable.", true);
                    }
                    return;
                };
                let model_id = id.to_string();
                let catalog = catalog.clone();
                let state = Arc::clone(&state);
                let engine = engine.clone();
                let hub_w = hub_weak.clone();
                let ov_w = overlay_weak.clone();
                rt.spawn(async move {
                    let (msg, is_err) = match manager.remove(&model_id).await {
                        Ok(()) => {
                            let mut st = state.lock().expect("state");
                            st.model_errors.remove(&model_id);
                            st.model_progress.remove(&model_id);
                            (format!("Deleted '{model_id}'."), false)
                        }
                        Err(e) => (format!("Failed to delete model: {e}"), true),
                    };
                    refresh_models(&catalog, Some(&manager), &state, &hub_w).await;
                    let _ = engine.send(EngineCommand::RefreshModels).await;
                    refresh_engine_readiness(&engine, &state, &hub_w, &ov_w).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            set_settings_feedback(&hub, msg, is_err);
                        }
                    });
                });
            });
        }
        {
            let catalog = self.catalog.clone();
            let mgr = self.model_manager.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_verify_model(move |id| {
                let Some(manager) = mgr.clone() else {
                    return;
                };
                let model_id = id.to_string();
                {
                    let mut st = state.lock().expect("state");
                    st.model_phases
                        .insert(model_id.clone(), UiDownloadPhase::Verifying);
                }
                let catalog = catalog.clone();
                let state = Arc::clone(&state);
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    refresh_models(&catalog, Some(&manager), &state, &hub_w).await;
                    let (msg, is_err) = match manager.verify(&model_id).await {
                        Ok(ModelStatus::Installed { .. }) => {
                            let mut st = state.lock().expect("state");
                            st.model_errors.remove(&model_id);
                            (format!("Model '{model_id}' integrity verified."), false)
                        }
                        Ok(ModelStatus::Corrupt { reason }) => {
                            let mut st = state.lock().expect("state");
                            st.model_errors.insert(model_id.clone(), reason.clone());
                            (format!("Model '{model_id}' corrupt: {reason}"), true)
                        }
                        Ok(ModelStatus::Downloading { .. }) => (
                            format!("Model '{model_id}' download is in progress."),
                            false,
                        ),
                        Ok(ModelStatus::NotInstalled) => {
                            (format!("Model '{model_id}' is not installed."), true)
                        }
                        Err(e) => {
                            let err = e.to_string();
                            let mut st = state.lock().expect("state");
                            st.model_errors.insert(model_id.clone(), err.clone());
                            (format!("Verify failed: {err}"), true)
                        }
                    };
                    {
                        let mut st = state.lock().expect("state");
                        st.model_phases.remove(&model_id);
                    }
                    refresh_models(&catalog, Some(&manager), &state, &hub_w).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            set_settings_feedback(&hub, msg, is_err);
                        }
                    });
                });
            });
        }
        {
            let state = Arc::clone(&self.state);
            let paths = self.paths.clone();
            let engine = self.engine.clone();
            let hub_weak = self.hub.as_weak();
            let overlay_weak = self.overlay.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_save_settings(move || {
                let cfg = {
                    let mut st = state.lock().expect("state");
                    if let Some(hub) = hub_weak.upgrade() {
                        let raw_name = hub.get_user_name().to_string();
                        let trimmed = raw_name.trim();
                        st.config.user_name = if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed.to_string())
                        };
                        hub.set_greeting(SharedString::from(current_personalized_greeting(
                            st.config.user_name.as_deref(),
                        )));
                        st.config.hotkeys.push_to_talk = hub.get_hk_ptt().to_string();
                        st.config.hotkeys.hands_free = hub.get_hk_hands_free().to_string();
                        st.config.hotkeys.polish = hub.get_hk_polish().to_string();
                        st.config.hotkeys.scratchpad = hub.get_hk_scratchpad().to_string();
                        st.config.hotkeys.cancel = hub.get_hk_cancel().to_string();
                        st.config.audio.sound_cues = hub.get_sound_cues();
                        st.config.launch_at_login = hub.get_launch_at_login();
                        st.config.retention =
                            index_to_retention(hub.get_selected_retention_index());
                        apply_hotkey_keycaps(
                            &hub,
                            overlay_weak.upgrade().as_ref(),
                            &st.config.hotkeys,
                        );
                    }
                    st.config.clone()
                };
                let path = paths.config_file.clone();
                let engine = engine.clone();
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    let (msg, is_err) = match cfg.save(&path) {
                        Ok(()) => {
                            let _ = engine
                                .send(EngineCommand::ReloadConfig(Box::new(cfg)))
                                .await;
                            ("Settings saved.".to_string(), false)
                        }
                        Err(e) => (format!("Failed to save settings: {e}"), true),
                    };
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            hub.set_settings_save_status(SharedString::from(if is_err {
                                ""
                            } else {
                                "Saved"
                            }));
                            set_settings_feedback(&hub, msg, is_err);
                        }
                    });
                });
            });
        }

        // Onboarding callbacks (honest state machine in onboarding_vm.rs)
        {
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            self.hub.on_copy_sample_prompt(move || {
                let ok = arboard::Clipboard::new()
                    .and_then(|mut cb| cb.set_text(SAMPLE_EXTERNAL_PROMPT))
                    .is_ok();
                if ok {
                    // Copying the sample prompt NEVER marks Step 6 done.
                    let mut st = state.lock().expect("state");
                    st.onboarding.on_sample_prompt_copied();
                }
                if let Some(hub) = hub_weak.upgrade() {
                    sync_onboarding_banner(&state, &hub);
                }
            });
        }
        // Onboarding step navigation & interactive callbacks
        {
            let state = Arc::clone(&self.state);
            let catalog = self.catalog.clone();
            let paths = self.paths.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_onboarding_continue(move || {
                let cfg = {
                    let mut st = state.lock().expect("state");
                    if !st.onboarding.continue_step() {
                        return;
                    }
                    if st.onboarding.current_step != 3 {
                        st.mic_probe_cancel.store(true, Ordering::Release);
                    }
                    let mut cfg = st.config.clone();
                    st.onboarding.apply_to_config(&mut cfg);
                    st.config = cfg.clone();
                    cfg
                };
                if let Some(hub) = hub_weak.upgrade() {
                    sync_onboarding_full(&state, &catalog, &hub);
                }
                let path = paths.config_file.clone();
                rt.spawn(async move {
                    let _ = cfg.save(&path);
                });
            });
        }
        {
            let state = Arc::clone(&self.state);
            let catalog = self.catalog.clone();
            let paths = self.paths.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_onboarding_back(move || {
                let cfg = {
                    let mut st = state.lock().expect("state");
                    if !st.onboarding.back() {
                        return;
                    }
                    if st.onboarding.current_step != 3 {
                        st.mic_probe_cancel.store(true, Ordering::Release);
                    }
                    let mut cfg = st.config.clone();
                    st.onboarding.apply_to_config(&mut cfg);
                    st.config = cfg.clone();
                    cfg
                };
                if let Some(hub) = hub_weak.upgrade() {
                    sync_onboarding_full(&state, &catalog, &hub);
                }
                let path = paths.config_file.clone();
                rt.spawn(async move {
                    let _ = cfg.save(&path);
                });
            });
        }
        {
            let state = Arc::clone(&self.state);
            let catalog = self.catalog.clone();
            let paths = self.paths.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_onboarding_skip_step(move || {
                let cfg = {
                    let mut st = state.lock().expect("state");
                    if !st.onboarding.skip_current_step() {
                        return;
                    }
                    let mut cfg = st.config.clone();
                    st.onboarding.apply_to_config(&mut cfg);
                    st.config = cfg.clone();
                    cfg
                };
                if let Some(hub) = hub_weak.upgrade() {
                    sync_onboarding_full(&state, &catalog, &hub);
                }
                let path = paths.config_file.clone();
                rt.spawn(async move {
                    let _ = cfg.save(&path);
                });
            });
        }
        {
            let state = Arc::clone(&self.state);
            let catalog = self.catalog.clone();
            let hub_weak = self.hub.as_weak();
            self.hub.on_onboarding_select_language(move |idx| {
                let langs = crate::onboarding_vm::language_options_from_catalog(&catalog);
                if let Some(opt) = langs.get(idx.max(0) as usize) {
                    let mut st = state.lock().expect("state");
                    st.onboarding.select_language(&opt.code, &catalog);
                }
                if let Some(hub) = hub_weak.upgrade() {
                    sync_onboarding_full(&state, &catalog, &hub);
                }
            });
        }
        {
            let state = Arc::clone(&self.state);
            let catalog = self.catalog.clone();
            let hub_weak = self.hub.as_weak();
            self.hub.on_onboarding_open_notepad(move || {
                #[cfg(target_os = "windows")]
                let ok = std::process::Command::new("notepad.exe").spawn().is_ok();
                #[cfg(not(target_os = "windows"))]
                let ok = false;
                if ok {
                    state
                        .lock()
                        .expect("state")
                        .onboarding
                        .on_notepad_launched();
                }
                if let Some(hub) = hub_weak.upgrade() {
                    sync_onboarding_full(&state, &catalog, &hub);
                }
            });
        }
        {
            let state = Arc::clone(&self.state);
            let paths = self.paths.clone();
            let store = self.store.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_onboarding_skip(move || {
                stop_onboarding_listeners(&state);
                let cfg = {
                    let mut st = state.lock().expect("state");
                    st.onboarding.skip_setup();
                    let mut cfg = st.config.clone();
                    st.onboarding.apply_to_config(&mut cfg);
                    st.config = cfg.clone();
                    cfg
                };
                persist_onboarding_config(cfg, &paths, &store, &state, &hub_weak, &rt);
            });
        }
        {
            let state = Arc::clone(&self.state);
            let paths = self.paths.clone();
            let store = self.store.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_onboarding_complete(move || {
                stop_onboarding_listeners(&state);
                let cfg = {
                    let mut st = state.lock().expect("state");
                    let _ = st.onboarding.continue_step();
                    let mut cfg = st.config.clone();
                    st.onboarding.apply_to_config(&mut cfg);
                    st.config = cfg.clone();
                    cfg
                };
                persist_onboarding_config(cfg, &paths, &store, &state, &hub_weak, &rt);
            });
        }
        // Real non-blocking microphone probe (up to 5 s on a dedicated worker thread)
        {
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            self.hub.on_test_mic(move || {
                let (device_id, cancel_flag) = {
                    let mut st = state.lock().expect("state");
                    st.mic_probe_cancel.store(true, Ordering::Release);
                    let flag = Arc::new(AtomicBool::new(false));
                    st.mic_probe_cancel = Arc::clone(&flag);
                    (st.config.audio.device.clone(), flag)
                };
                if let Some(hub) = hub_weak.upgrade() {
                    hub.set_mic_testing(true);
                    hub.set_step2_done(false);
                    hub.set_mic_level(0.0);
                    hub.set_mic_status(SharedString::from("Listening for microphone input (5s)…"));
                }
                let state_bg = Arc::clone(&state);
                let hub_bg = hub_weak.clone();
                let _ = std::thread::Builder::new()
                    .name("agam-mic-probe".into())
                    .spawn(move || {
                        let capture = CpalCapture::new();
                        let (tx, mut rx) = tokio::sync::mpsc::channel(64);
                        let mut stream = match capture.start(device_id.as_deref(), 16_000, 0, tx) {
                            Ok(s) => s,
                            Err(e) => {
                                let msg = format!(
                                    "Microphone access blocked or unavailable ({e}). Enable microphone access in Windows Settings → Privacy → Microphone, then click Test mic."
                                );
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(hub) = hub_bg.upgrade() {
                                        hub.set_mic_testing(false);
                                        hub.set_mic_level(0.0);
                                        hub.set_mic_status(SharedString::from(msg));
                                    }
                                });
                                return;
                            }
                        };

                        let start = Instant::now();
                        let max_dur = Duration::from_secs(5);
                        let mut last_ui = Instant::now() - Duration::from_millis(100);
                        let mut frames_seen = 0u64;
                        let mut peak_rms = 0.0f32;
                        let mut cancelled = false;

                        while start.elapsed() < max_dur {
                            if cancel_flag.load(Ordering::Acquire) {
                                cancelled = true;
                                break;
                            }
                            match rx.try_recv() {
                                Ok(frame) => {
                                    frames_seen += 1;
                                    if frame.rms > peak_rms {
                                        peak_rms = frame.rms;
                                    }
                                    let scaled = (frame.rms * 5.0).clamp(0.0, 1.0);
                                    if last_ui.elapsed() >= Duration::from_millis(50) {
                                        last_ui = Instant::now();
                                        let hb = hub_bg.clone();
                                        let _ = slint::invoke_from_event_loop(move || {
                                            if let Some(hub) = hb.upgrade() {
                                                hub.set_mic_level(scaled);
                                            }
                                        });
                                    }
                                    if peak_rms >= 0.025 && frames_seen >= 6 {
                                        break;
                                    }
                                }
                                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                                    std::thread::sleep(Duration::from_millis(20));
                                }
                                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => break,
                            }
                        }

                        let _ = stream.stop();
                        if cancelled {
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(hub) = hub_bg.upgrade() {
                                    hub.set_mic_testing(false);
                                    hub.set_mic_level(0.0);
                                    hub.set_mic_status(SharedString::from(
                                        "Microphone check stopped. Click Test mic to try again.",
                                    ));
                                }
                            });
                            return;
                        }
                        let passed = frames_seen > 0 && peak_rms >= 0.01;
                        if passed {
                            state_bg.lock().expect("state").mic_tested = true;
                        }
                        let msg = if passed {
                            format!(
                                "Microphone verified (peak signal {:.0}%).",
                                (peak_rms * 500.0).clamp(0.0, 100.0)
                            )
                        } else if frames_seen == 0 {
                            "No audio frames received. Check that your mic isn't muted or in use, choose another input in Settings → Audio & Hotkeys, then click Test mic."
                                .to_string()
                        } else {
                            "Microphone opened, but no voice was detected. Check your mute switch or input volume, then click Test mic."
                                .to_string()
                        };
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(hub) = hub_bg.upgrade() {
                                hub.set_mic_testing(false);
                                hub.set_step2_done(passed);
                                if !passed {
                                    hub.set_mic_level(0.0);
                                }
                                hub.set_mic_status(SharedString::from(msg));
                            }
                        });
                    });
            });
        }
    }

    /// Launch lazy startup hydration, event-driven tray dispatch, recording-only
    /// waveform animation timer, and run the Slint event loop (zero idle polling!).
    pub fn run(self) -> Result<()> {
        // Hydrate engine readiness + Home stats/history on startup.
        // All secondary tabs hydrate lazily on first open.
        {
            let engine = self.engine.clone();
            let state = Arc::clone(&self.state);
            let hub_w = self.hub.as_weak();
            let ov_w = self.overlay.as_weak();
            self.runtime.spawn(async move {
                refresh_engine_readiness(&engine, &state, &hub_w, &ov_w).await;
            });
        }
        if self.ui_config.open_hub_on_start {
            let store = self.store.clone();
            let state = Arc::clone(&self.state);
            let hub_w = self.hub.as_weak();
            self.runtime.spawn(async move {
                refresh_home(&store, &state, &hub_w).await;
                let total_history = refresh_history(&store, &state, &hub_w, None, false).await;
                let should_onboard = {
                    let mut st = state.lock().expect("state");
                    if !st.onboarding_checked {
                        st.onboarding_checked = true;
                        OnboardingVm::should_auto_open_on_start(total_history, &st.config)
                    } else {
                        false
                    }
                };
                if should_onboard {
                    let hb = hub_w.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hb.upgrade() {
                            hub.set_current_tab(6);
                        }
                    });
                }
            });
        }

        // Subscribe to Windows lifecycle events (ShowHub, ExplicitQuit, DisplayChanged, Power/Session)
        if let Some(mut life_rx) = self.lifecycle_rx {
            let quit_flag = Arc::clone(&self.quit_requested);
            let engine_l = self.engine.clone();
            let hub_l = self.hub.as_weak();
            let overlay_l = self.overlay.as_weak();
            let state_l = Arc::clone(&self.state);
            let store_l = self.store.clone();
            let rt_l = self.runtime.clone();

            self.runtime.spawn(async move {
                loop {
                    match life_rx.recv().await {
                        Ok(LifecycleEvent::ShowHub) => {
                            let dark = state_l.lock().expect("state").dark_mode;
                            let hb = hub_l.clone();
                            let st_clone = store_l.clone();
                            let st_r_outer = Arc::clone(&state_l);
                            let rt_ref = rt_l.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(hub) = hb.upgrade() {
                                    let _ = hub.show();
                                    let _ = overlay_pos::restore_and_focus_hub("Agam", dark);
                                    let hb_r = hb.clone();
                                    let st_r = Arc::clone(&st_r_outer);
                                    rt_ref.spawn(async move {
                                        refresh_home(&st_clone, &st_r, &hb_r).await;
                                        let _ =
                                            refresh_history(&st_clone, &st_r, &hb_r, None, false)
                                                .await;
                                    });
                                }
                            });
                        }
                        Ok(LifecycleEvent::ExplicitQuit) => {
                            info!("explicit quit requested via lifecycle window");
                            trigger_explicit_quit(&quit_flag, &engine_l, &rt_l);
                            break;
                        }
                        Ok(LifecycleEvent::DisplayChanged) => {
                            let ov_w = overlay_l.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ov) = ov_w.upgrade() {
                                    let scale = ov.window().scale_factor();
                                    let _ = overlay_pos::position_and_configure_overlay(
                                        OVERLAY_TITLE,
                                        OVERLAY_LOGICAL_W,
                                        OVERLAY_LOGICAL_H,
                                        scale,
                                    );
                                    ov.window().request_redraw();
                                }
                            });
                        }
                        Ok(LifecycleEvent::PowerSuspend | LifecycleEvent::SessionLock) => {
                            stop_onboarding_listeners(&state_l);
                            {
                                let mut st = state_l.lock().expect("state");
                                st.is_active = false;
                                st.is_recording = false;
                                st.audio_level = 0.0;
                            }
                            let _ = slint::invoke_from_event_loop(trigger_main_thread_sync);
                        }
                        Ok(LifecycleEvent::PowerResume | LifecycleEvent::SessionUnlock) => {
                            let ov_w = overlay_l.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ov) = ov_w.upgrade() {
                                    let scale = ov.window().scale_factor();
                                    let _ = overlay_pos::position_and_configure_overlay(
                                        OVERLAY_TITLE,
                                        OVERLAY_LOGICAL_W,
                                        OVERLAY_LOGICAL_H,
                                        scale,
                                    );
                                }
                            });
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });
        }

        // Subscribe to AgamEvent stream and marshal onto Slint event loop
        {
            let mut rx = self.engine.subscribe();
            let overlay_w = self.overlay.as_weak();
            let hub_w = self.hub.as_weak();
            let state = Arc::clone(&self.state);
            let sounds = self.sounds.clone();
            let store = self.store.clone();
            let engine = self.engine.clone();
            let catalog = self.catalog.clone();
            let rt_handle = self.runtime.clone();

            self.runtime.spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(ev) => {
                            handle_engine_event(
                                ev, &overlay_w, &hub_w, &state, &sounds, &store, &engine, &catalog,
                                &rt_handle,
                            );
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                            debug!(skipped = n, "ui event subscriber lagged");
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });
        }

        // Event-driven tray menu handler (zero idle polling!)
        let tray_ref = self.tray.clone();
        if let Some(t) = &tray_ref {
            let state_ev = Arc::clone(&self.state);
            let quit_ev = Arc::clone(&self.quit_requested);
            let engine_ev = self.engine.clone();
            let hub_ev = self.hub.as_weak();
            let store_ev = self.store.clone();
            let rt_ev = self.runtime.clone();

            t.borrow().install_event_handler(move |action| {
                let state_ev = Arc::clone(&state_ev);
                let quit_ev = Arc::clone(&quit_ev);
                let engine_ev = engine_ev.clone();
                let hub_ev = hub_ev.clone();
                let store_ev = store_ev.clone();
                let rt_ev = rt_ev.clone();
                let _ = slint::invoke_from_event_loop(move || match action {
                    TrayAction::ToggleDictation => {
                        let is_active = state_ev.lock().expect("state").is_active;
                        let eng = engine_ev.clone();
                        rt_ev.spawn(async move {
                            let cmd = if is_active {
                                EngineCommand::StopCapture
                            } else {
                                EngineCommand::StartCapture {
                                    mode: DictationMode::Dictation,
                                }
                            };
                            let _ = eng.send(cmd).await;
                        });
                    }
                    TrayAction::SwitchAsr(id) => {
                        let eng = engine_ev.clone();
                        rt_ev.spawn(async move {
                            let _ = eng.send(EngineCommand::SwitchAsrBackend { id }).await;
                        });
                    }
                    TrayAction::SwitchLlm(id) => {
                        let eng = engine_ev.clone();
                        rt_ev.spawn(async move {
                            let _ = eng.send(EngineCommand::SwitchLlmBackend { id }).await;
                        });
                    }
                    TrayAction::SelectMic(name) => {
                        {
                            let mut st = state_ev.lock().expect("state");
                            st.active_mic = name.clone();
                            st.config.audio.device = if name == "System Default" {
                                None
                            } else {
                                Some(name.clone())
                            };
                        }
                        if let Some(hub) = hub_ev.upgrade() {
                            hub.set_active_mic(SharedString::from(&name));
                        }
                        trigger_main_thread_sync();
                    }
                    TrayAction::OpenHub => {
                        if let Some(hub) = hub_ev.upgrade() {
                            let _ = hub.show();
                            let dark = state_ev.lock().expect("state").dark_mode;
                            let _ = overlay_pos::restore_and_focus_hub("Agam", dark);
                            let hb = hub_ev.clone();
                            let st_clone = store_ev.clone();
                            let st_r = Arc::clone(&state_ev);
                            rt_ev.spawn(async move {
                                refresh_home(&st_clone, &st_r, &hb).await;
                                let _ = refresh_history(&st_clone, &st_r, &hb, None, false).await;
                            });
                        }
                    }
                    TrayAction::OpenSettings => {
                        if let Some(hub) = hub_ev.upgrade() {
                            hub.set_current_tab(5);
                            let _ = hub.show();
                            let dark = state_ev.lock().expect("state").dark_mode;
                            let _ = overlay_pos::restore_and_focus_hub("Agam", dark);
                        }
                    }
                    TrayAction::TogglePause => {
                        let paused = {
                            let mut st = state_ev.lock().expect("state");
                            st.paused = !st.paused;
                            st.paused
                        };
                        trigger_main_thread_sync();
                        let eng = engine_ev.clone();
                        rt_ev.spawn(async move {
                            let _ = eng.send(EngineCommand::SetPaused(paused)).await;
                        });
                    }
                    TrayAction::Quit => {
                        info!("quit requested from tray");
                        trigger_explicit_quit(&quit_ev, &engine_ev, &rt_ev);
                    }
                });
            });
        }

        // Recording-only waveform timer + processing-only dot trio timer + dirty-checked tray sync.
        // Zero timer wakeups while idle!
        let wave_timer = Rc::new(Timer::default());
        let wave_timer_hook = Rc::clone(&wave_timer);
        let dot_timer = Rc::new(Timer::default());
        let dot_timer_hook = Rc::clone(&dot_timer);
        let state_sync = Arc::clone(&self.state);
        let ov_sync = self.overlay.as_weak();
        let tray_sync = tray_ref.clone();

        MAIN_THREAD_SYNC.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move || {
                let (
                    recording,
                    processing,
                    active,
                    paused,
                    asr,
                    llm,
                    mic,
                    shortcut,
                    level,
                    phase,
                    reduce_motion,
                ) = {
                    let st = state_sync.lock().expect("state");
                    (
                        st.is_recording,
                        st.is_processing,
                        st.is_active,
                        st.paused,
                        st.active_asr.clone(),
                        st.active_llm.clone(),
                        st.active_mic.clone(),
                        format_shortcut_display(&st.config.hotkeys.push_to_talk),
                        st.audio_level,
                        st.wave_phase,
                        st.reduce_motion,
                    )
                };

                if let Some(t) = &tray_sync {
                    let mut tray = t.borrow_mut();
                    tray.set_dictating(active);
                    tray.set_paused(paused);
                    tray.set_shortcut_label(&shortcut);
                    tray.set_active_asr(&asr);
                    tray.set_active_llm(&llm);
                    tray.set_active_mic(&mic);
                    let (vis, tip) = if recording {
                        (TrayVisualState::Listening, "Agam — Listening")
                    } else if active {
                        (TrayVisualState::Processing, "Agam — Processing")
                    } else if paused {
                        (TrayVisualState::Paused, "Agam — Paused")
                    } else {
                        (TrayVisualState::Idle, "Agam — Ready")
                    };
                    tray.set_visual_state(vis, tip);
                }

                if recording {
                    if !wave_timer_hook.running() {
                        let st_t = Arc::clone(&state_sync);
                        let ov_t = ov_sync.clone();
                        wave_timer_hook.start(
                            TimerMode::Repeated,
                            Duration::from_millis(50),
                            move || {
                                let (lvl, ph) = {
                                    let mut st = st_t.lock().expect("state");
                                    st.wave_phase += 0.35;
                                    (st.audio_level, st.wave_phase)
                                };
                                if let Some(ov) = ov_t.upgrade() {
                                    ov.set_wave_bars(ModelRc::new(VecModel::from(
                                        compute_wave_bars(lvl, ph, OVERLAY_WAVE_BARS),
                                    )));
                                }
                            },
                        );
                    } else if let Some(ov) = ov_sync.upgrade() {
                        ov.set_wave_bars(ModelRc::new(VecModel::from(compute_wave_bars(
                            level,
                            phase,
                            OVERLAY_WAVE_BARS,
                        ))));
                    }
                } else if wave_timer_hook.running() {
                    wave_timer_hook.stop();
                }

                if processing && !reduce_motion {
                    if !dot_timer_hook.running() {
                        let st_d = Arc::clone(&state_sync);
                        let ov_d = ov_sync.clone();
                        dot_timer_hook.start(
                            TimerMode::Repeated,
                            Duration::from_millis(240),
                            move || {
                                let dot = {
                                    let mut st = st_d.lock().expect("state");
                                    st.processing_dot = (st.processing_dot + 1) % 3;
                                    st.processing_dot
                                };
                                if let Some(ov) = ov_d.upgrade() {
                                    ov.set_processing_dot(dot);
                                }
                            },
                        );
                    }
                } else if dot_timer_hook.running() {
                    dot_timer_hook.stop();
                }
            }));
        });

        let open_hub = self.ui_config.open_hub_on_start;
        let enable_overlay = self.ui_config.enable_overlay;
        let initial_dark = self.state.lock().expect("state").dark_mode;

        if open_hub {
            if let Err(e) = self.hub.show() {
                warn!(error = %e, "failed to show Hub window");
            } else {
                info!("Hub window show() requested");
                let styled = overlay_pos::style_hub_window_themed("Agam", initial_dark);
                debug!(styled, "initial hub title-bar styling attempt");
            }
        }
        // Overlay stays hidden when idle (zero idle animation / zero click interception).
        let _ = enable_overlay;

        // Ensure Hub is mapped once the Slint event loop is active
        // (works around winit Windows occasionally leaving a secondary window hidden on startup).
        let hub_show_w = self.hub.as_weak();
        let state_show = Arc::clone(&self.state);
        Timer::single_shot(Duration::from_millis(150), move || {
            if open_hub && let Some(hub) = hub_show_w.upgrade() {
                let vis = hub.window().is_visible();
                info!(visible = vis, "Hub window post-start visibility check");
                if !vis {
                    let _ = hub.hide();
                    if let Err(e) = hub.show() {
                        warn!(error = %e, "Hub window retry show() failed");
                    }
                }
                hub.window().request_redraw();
                let dark = state_show.lock().expect("state").dark_mode;
                let styled = overlay_pos::style_hub_window_themed("Agam", dark);
                info!(
                    styled,
                    dark, "Hub window post-start title-bar styling applied"
                );
            }
        });

        let loop_res = slint::run_event_loop()
            .map_err(|e| agam_core::AgamError::Other(format!("slint event loop error: {e}")));

        MAIN_THREAD_SYNC.with(|slot| {
            slot.borrow_mut().take();
        });
        tray_icon::menu::MenuEvent::set_event_handler(None);

        loop_res
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_engine_event(
    ev: AgamEvent,
    overlay_w: &Weak<OverlayWindow>,
    hub_w: &Weak<HubWindow>,
    state: &Arc<Mutex<UiState>>,
    sounds: &SoundPlayer,
    store: &Store,
    engine: &EngineHandle,
    catalog: &ModelCatalog,
    rt: &tokio::runtime::Handle,
) {
    match ev {
        AgamEvent::StateChanged { state: dstate, .. } => {
            let (pill_state, label, _tray_vis) = map_dictation_state(&dstate);
            let active = dstate.is_active();
            let recording = matches!(dstate, DictationState::Recording);
            let processing = active && !recording;
            {
                let mut st = state.lock().expect("state");
                st.is_active = active;
                st.is_recording = recording;
                st.is_processing = processing;
                if matches!(dstate, DictationState::Saved) {
                    st.first_dictation_done = true;
                }
                if !active {
                    st.audio_level = 0.0;
                }
            }
            match dstate {
                DictationState::Recording => sounds.play(SoundCue::Start),
                DictationState::Finalizing => sounds.play(SoundCue::Stop),
                DictationState::Error(_) => sounds.play(SoundCue::Error),
                _ => {}
            }
            let ov_w = overlay_w.clone();
            let hb_w = hub_w.clone();
            let first_done = matches!(dstate, DictationState::Saved);
            let state_hide = Arc::clone(state);
            let _ = slint::invoke_from_event_loop(move || {
                trigger_main_thread_sync();
                if let Some(ov) = ov_w.upgrade() {
                    ov.set_pill_state(SharedString::from(pill_state));
                    ov.set_status_text(SharedString::from(&label));
                    ov.set_show_cancel(active);
                    if active {
                        let scale = ov.window().scale_factor();
                        let _ = ov.show();
                        let _ = overlay_pos::position_and_configure_overlay(
                            OVERLAY_TITLE,
                            OVERLAY_LOGICAL_W,
                            OVERLAY_LOGICAL_H,
                            scale,
                        );
                    } else {
                        ov.set_partial_text(SharedString::from(""));
                        let st = state_hide.lock().expect("state");
                        if pill_state == "idle" && st.overlay_done_gen == 0 {
                            let _ = ov.hide();
                        }
                    }
                }
                if let Some(hub) = hb_w.upgrade() {
                    hub.set_is_active(active);
                    hub.set_state_label(SharedString::from(&label));
                    if first_done {
                        hub.set_step3_done(true);
                    }
                }
            });
        }
        AgamEvent::AudioLevel(level) => {
            let clamped = level.clamp(0.0, 1.0);
            {
                let mut st = state.lock().expect("state");
                st.audio_level = clamped;
            }
            let ov_w = overlay_w.clone();
            let hb_w = hub_w.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ov) = ov_w.upgrade() {
                    ov.set_audio_level(clamped);
                }
                if let Some(hub) = hb_w.upgrade() {
                    hub.set_mic_level(clamped);
                }
            });
        }
        AgamEvent::Partial(text) => {
            let ov_w = overlay_w.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ov) = ov_w.upgrade() {
                    ov.set_partial_text(SharedString::from(text));
                }
            });
        }
        AgamEvent::Final { final_text, .. } => {
            let ov_w = overlay_w.clone();
            let ov_hide = overlay_w.clone();
            let store = store.clone();
            let state = Arc::clone(state);
            let state_done = Arc::clone(&state);
            let hb_w = hub_w.clone();
            let done_gen = {
                let mut st = state.lock().expect("state");
                st.onboarding.on_transcription_final(&final_text);
                st.overlay_done_gen = st.overlay_done_gen.wrapping_add(1).max(1);
                st.overlay_done_gen
            };
            rt.spawn(async move {
                refresh_home(&store, &state, &hb_w).await;
                let _ = refresh_history(&store, &state, &hb_w, None, false).await;
            });
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ov) = ov_w.upgrade() {
                    let scale = ov.window().scale_factor();
                    ov.set_pill_state(SharedString::from("done"));
                    ov.set_partial_text(SharedString::from(final_text));
                    ov.set_show_cancel(false);
                    let _ = ov.show();
                    let _ = overlay_pos::position_and_configure_overlay(
                        OVERLAY_TITLE,
                        OVERLAY_LOGICAL_W,
                        OVERLAY_LOGICAL_H,
                        scale,
                    );
                }
                // Hold Done check for 600ms, then fade out and hide
                Timer::single_shot(Duration::from_millis(OVERLAY_DONE_HOLD_MS), move || {
                    let should_hide = {
                        let mut st = state_done.lock().expect("state");
                        if st.overlay_done_gen == done_gen && !st.is_active {
                            st.overlay_done_gen = 0;
                            true
                        } else {
                            false
                        }
                    };
                    if should_hide && let Some(ov) = ov_hide.upgrade() {
                        ov.set_pill_state(SharedString::from("idle"));
                        ov.set_partial_text(SharedString::from(""));
                        let _ = ov.hide();
                    }
                });
            });
        }
        AgamEvent::Inserted { outcome } => {
            if matches!(outcome, PasteOutcome::Pasted | PasteOutcome::Typed) {
                sounds.play(SoundCue::Paste);
            }
        }
        AgamEvent::Error { stage, message } => {
            sounds.play(SoundCue::Error);
            let ov_w = overlay_w.clone();
            let hb_w = hub_w.clone();
            let is_asr_unavail = stage == "asr_unavailable";
            let text = if is_asr_unavail {
                message.clone()
            } else {
                format!("{stage}: {message}")
            };
            let ov_text = if is_asr_unavail {
                truncate_overlay_error("Download a speech model first", OVERLAY_ERROR_MAX_CHARS)
            } else {
                truncate_overlay_error(&text, OVERLAY_ERROR_MAX_CHARS)
            };
            let err_gen = {
                let mut st = state.lock().expect("state");
                st.overlay_error_gen = st.overlay_error_gen.wrapping_add(1);
                st.overlay_error_gen
            };
            let state_reset = Arc::clone(state);
            let ov_reset = overlay_w.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ov) = ov_w.upgrade() {
                    let scale = ov.window().scale_factor();
                    ov.set_pill_state(SharedString::from("error"));
                    ov.set_status_text(SharedString::from(&ov_text));
                    ov.set_show_cancel(false);
                    let _ = ov.show();
                    let _ = overlay_pos::position_and_configure_overlay(
                        OVERLAY_TITLE,
                        OVERLAY_LOGICAL_W,
                        OVERLAY_LOGICAL_H,
                        scale,
                    );
                }
                if let Some(hub) = hb_w.upgrade() {
                    hub.set_state_label(SharedString::from(&text));
                    if is_asr_unavail {
                        hub.set_asr_ready(false);
                        hub.set_asr_setup_message(SharedString::from(&text));
                    }
                }
                Timer::single_shot(Duration::from_secs(3), move || {
                    let should_reset = {
                        let st = state_reset.lock().expect("state");
                        st.overlay_error_gen == err_gen && !st.is_active
                    };
                    if should_reset && let Some(ov) = ov_reset.upgrade() {
                        ov.set_pill_state(SharedString::from("idle"));
                        ov.set_status_text(SharedString::from(""));
                        let _ = ov.hide();
                    }
                });
            });
        }
        AgamEvent::BackendSwitched { kind, id } => {
            let streaming_opt = {
                let mut st = state.lock().expect("state");
                match kind {
                    BackendKind::Asr => {
                        st.active_asr = id.clone();
                        st.config.asr.default = id.clone();
                        let streaming = st.config.asr.streaming_partials
                            && catalog
                                .by_id(&id)
                                .map(|spec| spec.streaming)
                                .unwrap_or_else(|| id.starts_with("tinyasr-"));
                        st.active_asr_streaming = streaming;
                        Some(streaming)
                    }
                    BackendKind::Llm => {
                        st.active_llm = id.clone();
                        st.config.llm.default = id.clone();
                        None
                    }
                    BackendKind::Vad => None,
                }
            };
            let hb_w = hub_w.clone();
            let ov_w = overlay_w.clone();
            let _ = slint::invoke_from_event_loop(move || {
                trigger_main_thread_sync();
                if let Some(hub) = hb_w.upgrade() {
                    match kind {
                        BackendKind::Asr => hub.set_active_asr(SharedString::from(&id)),
                        BackendKind::Llm => hub.set_active_llm(SharedString::from(&id)),
                        BackendKind::Vad => {}
                    }
                }
                if let Some(streaming) = streaming_opt
                    && let Some(ov) = ov_w.upgrade()
                {
                    ov.set_streaming_enabled(streaming);
                }
            });
            if matches!(kind, BackendKind::Asr) {
                let eng = engine.clone();
                let st_bg = Arc::clone(state);
                let hb_bg = hub_w.clone();
                let ov_bg = overlay_w.clone();
                rt.spawn(async move {
                    refresh_engine_readiness(&eng, &st_bg, &hb_bg, &ov_bg).await;
                });
            }
        }
        AgamEvent::DictionarySuggestion {
            phrase,
            replacement,
        } => {
            {
                let mut st = state.lock().expect("state");
                if !st.suggestions.iter().any(|(p, _)| p == &phrase) {
                    st.suggestions.push((phrase, replacement));
                }
            }
            let store = store.clone();
            let state = Arc::clone(state);
            let hb_w = hub_w.clone();
            rt.spawn(async move {
                refresh_dictionary(&store, &state, &hb_w).await;
            });
        }
        AgamEvent::ModelDownloadProgress {
            model_id,
            downloaded,
            total,
        } => {
            let frac = total
                .filter(|&t| t > 0)
                .map(|t| (downloaded as f64 / t as f64).clamp(0.0, 1.0) as f32)
                .unwrap_or(0.0);
            {
                let mut st = state.lock().expect("state");
                st.model_progress
                    .insert(model_id, ModelStatus::Downloading { downloaded, total });
                st.onboarding.on_model_download_progress(frac);
            }
            let hb_w = hub_w.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(hub) = hb_w.upgrade() {
                    hub.set_model_downloading(true);
                    hub.set_model_download_progress(frac);
                }
            });
        }
        AgamEvent::MeetingDetected { app } => {
            let hb_w = hub_w.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(hub) = hb_w.upgrade() {
                    hub.set_meeting_feedback(SharedString::from(format!(
                        "Active call detected: {app}"
                    )));
                }
            });
        }
    }
}

async fn refresh_home(store: &Store, state: &Arc<Mutex<UiState>>, hub_w: &Weak<HubWindow>) {
    let today = day_string_from_ms(now_ms());
    let from_30 = day_string_from_ms(now_ms() - 30 * 24 * 60 * 60 * 1000);
    let today_words = store
        .query_stats_range(&today, &today)
        .await
        .ok()
        .and_then(|v| v.first().map(|d| d.words))
        .unwrap_or(0);
    let totals = store.stats_totals(from_30, today).await.ok();
    let streak_days = store.stats_streak_days().await.unwrap_or(0);
    let notes_count = store.count_notes().await.unwrap_or(0);
    let greeting = {
        let st = state.lock().expect("state");
        current_personalized_greeting(st.config.user_name.as_deref())
    };
    let streak_label = if streak_days == 1 {
        "1 day".to_string()
    } else {
        format!("{streak_days} days")
    };

    let hb_w = hub_w.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(hub) = hb_w.upgrade() {
            hub.set_greeting(SharedString::from(greeting));
            hub.set_words_today(SharedString::from(format_count(today_words)));
            hub.set_streak_label(SharedString::from(streak_label));
            hub.set_notes_count(SharedString::from(format_count(notes_count as i64)));
            if let Some(t) = totals {
                let wpm = if t.avg_wpm.is_finite() && t.avg_wpm > 0.0 {
                    format!("{:.0}", t.avg_wpm.round())
                } else {
                    "0".to_string()
                };
                hub.set_avg_wpm(SharedString::from(wpm));
                hub.set_time_saved(SharedString::from(format_time_saved(t.total_time_saved_s)));
            }
        }
    });
}

async fn refresh_history(
    store: &Store,
    state: &Arc<Mutex<UiState>>,
    hub_w: &Weak<HubWindow>,
    query: Option<String>,
    archived: bool,
) -> usize {
    let page = store
        .list_history(HistoryFilter {
            query,
            archived: Some(archived),
            limit: 200,
            ..Default::default()
        })
        .await;
    if let Ok(page) = page {
        let (pending_id, playing_id) = {
            let st = state.lock().expect("state");
            (
                st.pending_delete.as_ref().map(|(id, _)| id.clone()),
                st.playing_clip_id.clone(),
            )
        };
        let items: Vec<HistoryItem> = page
            .items
            .into_iter()
            .filter(|r| pending_id.as_deref() != Some(r.id.as_str()))
            .map(|r| to_history_item(r, playing_id.as_deref()))
            .collect();
        let count = items.len();
        let hb_w = hub_w.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(hub) = hb_w.upgrade() {
                hub.set_history_items(ModelRc::new(VecModel::from(items)));
            }
        });
        count
    } else {
        0
    }
}

async fn refresh_dictionary(store: &Store, state: &Arc<Mutex<UiState>>, hub_w: &Weak<HubWindow>) {
    let (dict_q, snip_q) = {
        let st = state.lock().expect("state");
        (st.dict_query.clone(), st.snippet_query.clone())
    };
    let hb_loading = hub_w.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(hub) = hb_loading.upgrade() {
            hub.set_dict_loading(true);
        }
    });
    let (all, load_err) = match store.list_dictionary(false).await {
        Ok(list) => (list, String::new()),
        Err(e) => {
            warn!(error = %e, "list_dictionary failed");
            (Vec::new(), format!("Database error: {e}"))
        }
    };
    let mut dict_items = Vec::new();
    let mut snippet_items = Vec::new();
    for entry in all {
        let query = if entry.is_snippet {
            snip_q.as_str()
        } else {
            dict_q.as_str()
        };
        if !matches_query(query, &[&entry.phrase, &entry.replacement]) {
            continue;
        }
        let item = DictItem {
            phrase: SharedString::from(entry.phrase),
            replacement: SharedString::from(entry.replacement),
            is_snippet: entry.is_snippet,
            manually_added: entry.manually_added,
            freq_used: entry.freq_used as i32,
            freq_seen: entry.freq_seen as i32,
        };
        if entry.is_snippet {
            snippet_items.push(item);
        } else {
            dict_items.push(item);
        }
    }
    let sugs: Vec<SuggestionItem> = state
        .lock()
        .expect("state")
        .suggestions
        .iter()
        .map(|(p, r)| SuggestionItem {
            phrase: SharedString::from(p),
            replacement: SharedString::from(r),
        })
        .collect();

    let hb_w = hub_w.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(hub) = hb_w.upgrade() {
            hub.set_dict_loading(false);
            hub.set_dict_error(SharedString::from(load_err));
            hub.set_dictionary_entries(ModelRc::new(VecModel::from(dict_items)));
            hub.set_snippet_entries(ModelRc::new(VecModel::from(snippet_items)));
            hub.set_suggestions(ModelRc::new(VecModel::from(sugs)));
        }
    });
}

async fn refresh_notes(store: &Store, query: &str, hub_w: &Weak<HubWindow>) {
    let query = query.to_string();
    let hb_loading = hub_w.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(hub) = hb_loading.upgrade() {
            hub.set_notes_loading(true);
        }
    });
    let (notes, load_err) = match store.list_notes(false, 200).await {
        Ok(list) => (list, String::new()),
        Err(e) => {
            warn!(error = %e, "list_notes failed");
            (Vec::new(), format!("Database error: {e}"))
        }
    };
    let items: Vec<NoteItem> = notes
        .into_iter()
        .filter(|n| matches_query(&query, &[&n.title, &n.content]))
        .map(|n| NoteItem {
            id: SharedString::from(n.id),
            title: SharedString::from(n.title),
            content: SharedString::from(n.content),
            modified: SharedString::from(format_timestamp_ms(n.modified_at)),
        })
        .collect();
    let hb_w = hub_w.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(hub) = hb_w.upgrade() {
            hub.set_notes_loading(false);
            hub.set_notes_error(SharedString::from(load_err));
            hub.set_notes(ModelRc::new(VecModel::from(items)));
        }
    });
}

async fn refresh_meetings(store: &Store, query: &str, hub_w: &Weak<HubWindow>) {
    let query = query.to_string();
    let hb_loading = hub_w.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(hub) = hb_loading.upgrade() {
            hub.set_meetings_loading(true);
        }
    });
    let (meetings, load_err) = match store.list_meetings(100).await {
        Ok(list) => (list, String::new()),
        Err(e) => {
            warn!(error = %e, "list_meetings failed");
            (Vec::new(), format!("Database error: {e}"))
        }
    };
    let items: Vec<MeetingListItem> = meetings
        .into_iter()
        .filter(|m| {
            matches_query(
                &query,
                &[&m.title, m.summary_md.as_deref().unwrap_or_default()],
            )
        })
        .map(|m| {
            let dur = m.ended_at.map(|e| (e - m.started_at).max(0)).unwrap_or(0);
            MeetingListItem {
                id: SharedString::from(m.id),
                title: SharedString::from(m.title),
                started: SharedString::from(format_timestamp_ms(m.started_at)),
                duration_label: SharedString::from(format_duration_ms(dur)),
                summary_md: SharedString::from(m.summary_md.unwrap_or_default()),
            }
        })
        .collect();
    let hb_w = hub_w.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(hub) = hb_w.upgrade() {
            hub.set_meetings_loading(false);
            hub.set_meetings_error(SharedString::from(load_err));
            hub.set_meetings(ModelRc::new(VecModel::from(items)));
        }
    });
}

async fn load_meeting_detail(store: &Store, hub_w: &Weak<HubWindow>, id: &str) {
    let meeting = store.get_meeting(id).await.ok().flatten();
    let speaker_rows = store.list_speakers().await.unwrap_or_default();
    let speakers: HashMap<i64, String> = speaker_rows
        .iter()
        .map(|s| (s.id, s.label.clone()))
        .collect();
    let segments = store.list_meeting_segments(id).await.unwrap_or_default();

    let mut seen_speaker_ids = std::collections::BTreeSet::new();
    let seg_items: Vec<MeetingSegmentItem> = segments
        .into_iter()
        .map(|s| {
            let sid = s.speaker_id.unwrap_or(0);
            if s.speaker_id.is_some() {
                seen_speaker_ids.insert(sid);
            }
            let label = s
                .speaker_id
                .and_then(|k| speakers.get(&k).cloned())
                .unwrap_or_else(|| "Speaker".into());
            MeetingSegmentItem {
                id: s.id as i32,
                speaker_id: sid as i32,
                speaker_label: SharedString::from(label),
                timestamp: SharedString::from(format_duration_ms(s.start_ms)),
                text: SharedString::from(s.text),
                color_index: (sid.abs() % 4) as i32,
            }
        })
        .collect();

    let speaker_chips: Vec<SpeakerChipItem> = speaker_rows
        .into_iter()
        .filter(|s| seen_speaker_ids.is_empty() || seen_speaker_ids.contains(&s.id))
        .map(|s| SpeakerChipItem {
            id: s.id as i32,
            label: SharedString::from(s.label),
            color_index: (s.id.abs() % 4) as i32,
        })
        .collect();

    let hb_w = hub_w.clone();
    let id_s = id.to_string();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(hub) = hb_w.upgrade() {
            hub.set_selected_meeting_id(SharedString::from(id_s));
            if let Some(m) = meeting {
                hub.set_selected_meeting_title(SharedString::from(m.title));
                hub.set_selected_meeting_summary(SharedString::from(
                    m.summary_md.unwrap_or_default(),
                ));
            }
            hub.set_meeting_speakers(ModelRc::new(VecModel::from(speaker_chips)));
            hub.set_meeting_segments(ModelRc::new(VecModel::from(seg_items)));
        }
    });
}

async fn render_meeting_markdown(
    store: &Store,
    id: &str,
) -> std::result::Result<(String, String), &'static str> {
    let Ok(Some(m)) = store.get_meeting(id).await else {
        return Err("Meeting not found.");
    };
    let speakers: HashMap<i64, String> = store
        .list_speakers()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|s| (s.id, s.label))
        .collect();
    let segments = store.list_meeting_segments(id).await.unwrap_or_default();

    let mut md = format!("# {}\n\n", m.title);
    if let Some(sum) = m.summary_md.as_deref()
        && !sum.trim().is_empty()
    {
        md.push_str("## Summary\n\n");
        md.push_str(sum);
        md.push_str("\n\n");
    }
    md.push_str("## Transcript\n\n");
    for seg in segments {
        let who = seg
            .speaker_id
            .and_then(|k| speakers.get(&k).cloned())
            .unwrap_or_else(|| "Speaker".into());
        md.push_str(&format!(
            "- **[{}] {}:** {}\n",
            format_duration_ms(seg.start_ms),
            who,
            seg.text
        ));
    }
    Ok((m.title, md))
}

async fn copy_meeting_to_clipboard(store: &Store, id: &str) -> (String, bool) {
    let (_, md) = match render_meeting_markdown(store, id).await {
        Ok(pair) => pair,
        Err(msg) => return (msg.into(), true),
    };
    match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(md)) {
        Ok(()) => ("Copied transcript Markdown to clipboard.".into(), false),
        Err(_) => ("Could not copy transcript to clipboard.".into(), true),
    }
}

async fn export_meeting_markdown(
    store: &Store,
    id: &str,
    export_dir: &std::path::Path,
) -> (String, bool) {
    let (title, md) = match render_meeting_markdown(store, id).await {
        Ok(pair) => pair,
        Err(msg) => return (msg.into(), true),
    };
    let slug: String = title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(40)
        .collect();
    let base = if slug.is_empty() {
        "meeting"
    } else {
        slug.as_str()
    };
    let short_id: String = id.chars().take(8).collect();
    let file_name = format!("{base}-{short_id}.md");
    let out_path = export_dir.join(&file_name);

    let file_ok = std::fs::create_dir_all(export_dir)
        .and_then(|_| std::fs::write(&out_path, &md))
        .is_ok();
    let clip_ok = arboard::Clipboard::new()
        .and_then(|mut cb| cb.set_text(md))
        .is_ok();

    match (file_ok, clip_ok) {
        (true, true) => (
            format!("Exported {file_name} and copied to clipboard."),
            false,
        ),
        (true, false) => (format!("Exported to {}", out_path.display()), false),
        (false, true) => (
            "Copied Markdown to clipboard (file export failed).".into(),
            false,
        ),
        (false, false) => (
            "Export failed — could not write file or clipboard.".into(),
            true,
        ),
    }
}

fn persist_settings_immediate(
    cfg: Config,
    path: std::path::PathBuf,
    engine: EngineHandle,
    hub_w: Weak<HubWindow>,
    rt: &tokio::runtime::Handle,
    ok_msg: &'static str,
) {
    rt.spawn(async move {
        let (msg, is_err) = match cfg.save(&path) {
            Ok(()) => {
                let _ = engine
                    .send(EngineCommand::ReloadConfig(Box::new(cfg)))
                    .await;
                (ok_msg.to_string(), false)
            }
            Err(e) => (format!("Failed to save setting: {e}"), true),
        };
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(hub) = hub_w.upgrade() {
                hub.set_settings_save_status(SharedString::from(if is_err { "" } else { "Saved" }));
                if is_err {
                    set_settings_feedback(&hub, msg, true);
                } else {
                    hub.set_settings_feedback_error(false);
                    hub.set_settings_feedback(SharedString::from(""));
                }
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn start_model_download(
    model_id: String,
    catalog: &ModelCatalog,
    mgr: Option<Arc<ModelManager>>,
    state: &Arc<Mutex<UiState>>,
    engine: &EngineHandle,
    hub_weak: &Weak<HubWindow>,
    overlay_weak: &Weak<OverlayWindow>,
    rt: &tokio::runtime::Handle,
) {
    let Some(manager) = mgr else {
        if let Some(hub) = hub_weak.upgrade() {
            set_settings_feedback(&hub, "Model manager unavailable.", true);
        }
        return;
    };
    // Dedup in-flight click synchronously before starting HTTP request.
    {
        let mut st = state.lock().expect("state");
        if st.model_progress.contains_key(&model_id) {
            return;
        }
        let total = catalog
            .all()
            .iter()
            .find(|s| s.id == model_id)
            .map(|s| s.size_bytes);
        st.model_errors.remove(&model_id);
        st.model_progress.insert(
            model_id.clone(),
            ModelStatus::Downloading {
                downloaded: 0,
                total,
            },
        );
    }
    let is_rec_model = recommended_asr_model_id(catalog).as_deref() == Some(model_id.as_str());
    if let Some(hub) = hub_weak.upgrade() {
        mark_model_downloading_on_ui(&hub, &model_id);
        if is_rec_model {
            hub.set_model_downloading(true);
            hub.set_model_download_progress(0.0);
        }
        set_settings_feedback(&hub, format!("Downloading '{model_id}'…"), false);
    }
    let catalog = catalog.clone();
    let state = Arc::clone(state);
    let engine = engine.clone();
    let hub_w = hub_weak.clone();
    let ov_w = overlay_weak.clone();
    rt.spawn(async move {
        refresh_models(&catalog, Some(&manager), &state, &hub_w).await;
        let seen_ids: Arc<Mutex<HashSet<String>>> = {
            let mut set = HashSet::new();
            set.insert(model_id.clone());
            Arc::new(Mutex::new(set))
        };
        let (tx, mut rx) = tokio::sync::mpsc::channel::<agam_models::DownloadProgress>(16);
        let prog_state = Arc::clone(&state);
        let prog_cat = catalog.clone();
        let prog_hub = hub_w.clone();
        let prog_mgr = Arc::clone(&manager);
        let seen_prog = Arc::clone(&seen_ids);
        let rec_id = recommended_asr_model_id(&catalog);
        let progress_task = tokio::spawn(async move {
            while let Some(p) = rx.recv().await {
                let frac = p
                    .total
                    .filter(|&t| t > 0)
                    .map(|t| (p.downloaded as f64 / t as f64).clamp(0.0, 1.0) as f32)
                    .unwrap_or(0.0);
                let is_rec = rec_id.as_deref() == Some(p.model_id.as_str());
                {
                    seen_prog
                        .lock()
                        .expect("seen_ids")
                        .insert(p.model_id.clone());
                    let mut st = prog_state.lock().expect("state");
                    st.model_progress.insert(
                        p.model_id.clone(),
                        ModelStatus::Downloading {
                            downloaded: p.downloaded,
                            total: p.total,
                        },
                    );
                    update_download_phase(&mut st.model_phases, &p.model_id, p.phase);
                }
                if is_rec {
                    let hb = prog_hub.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hb.upgrade() {
                            hub.set_model_download_progress(frac);
                        }
                    });
                }
                refresh_models(&prog_cat, Some(&prog_mgr), &prog_state, &prog_hub).await;
            }
        });
        let res = manager.download(&model_id, Some(tx), None).await;
        let _ = progress_task.await;
        {
            let tracked = seen_ids.lock().expect("seen_ids");
            let mut st = state.lock().expect("state");
            for id in tracked.iter() {
                st.model_progress.remove(id);
                st.model_phases.remove(id);
            }
            if let Err(ref e) = res {
                st.model_errors.insert(model_id.clone(), e.to_string());
            } else {
                st.model_errors.remove(&model_id);
            }
        }
        refresh_models(&catalog, Some(&manager), &state, &hub_w).await;
        if res.is_ok() {
            let _ = engine.send(EngineCommand::RefreshModels).await;
            refresh_engine_readiness(&engine, &state, &hub_w, &ov_w).await;
        }
        let (msg, is_err) = match res {
            Ok(_) => (format!("Downloaded and verified '{model_id}'."), false),
            Err(e) => (format!("Download failed: {e}"), true),
        };
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(hub) = hub_w.upgrade() {
                if is_rec_model {
                    hub.set_model_downloading(false);
                    if !is_err {
                        hub.set_model_download_progress(1.0);
                    }
                }
                set_settings_feedback(&hub, msg, is_err);
            }
        });
    });
}

async fn refresh_models(
    catalog: &ModelCatalog,
    manager: Option<&ModelManager>,
    state: &Arc<Mutex<UiState>>,
    hub_w: &Weak<HubWindow>,
) {
    let (mut statuses, phases, errors, active_asr, active_asr_streaming) = {
        let st = state.lock().expect("state");
        (
            st.model_progress.clone(),
            st.model_phases.clone(),
            st.model_errors.clone(),
            st.active_asr.clone(),
            st.active_asr_streaming,
        )
    };
    if let Some(mgr) = manager {
        for spec in catalog.all() {
            if !statuses.contains_key(&spec.id) {
                let disk_status = mgr
                    .status(&spec.id)
                    .await
                    .unwrap_or(ModelStatus::NotInstalled);
                statuses.insert(spec.id.clone(), disk_status);
            }
        }
    }

    let descriptors = build_model_descriptors(
        catalog,
        &statuses,
        &phases,
        &errors,
        &active_asr,
        Some(active_asr_streaming),
        |spec| ModelDescriptorExtras {
            engine_kind: (!spec.engine_kind.is_empty()).then(|| spec.engine_kind.clone()),
            streaming: Some(spec.streaming),
            compression: spec.compression.clone(),
            requires: spec.requires.clone(),
            archive_size_bytes: spec.archive_size_bytes,
            ..Default::default()
        },
    );

    let items: Vec<ModelItem> = descriptors
        .into_iter()
        .map(|d| {
            let state_str = d.state.as_str();
            let installed = matches!(
                d.state,
                models_vm::ModelUiState::Installed | models_vm::ModelUiState::Active
            );
            let downloading = d.state == models_vm::ModelUiState::Downloading;
            let verifying = d.state == models_vm::ModelUiState::Verifying;
            let active = d.state == models_vm::ModelUiState::Active;
            let corrupt = d.state == models_vm::ModelUiState::Failed;
            ModelItem {
                id: SharedString::from(d.id),
                display_name: SharedString::from(d.display_name),
                kind_label: SharedString::from(d.kind_label),
                engine_kind: SharedString::from(d.engine_kind.as_str()),
                engine_badge: SharedString::from(d.engine_badge),
                language_group: SharedString::from(d.language_group),
                languages_label: SharedString::from(d.languages_label),
                show_group_header: d.show_group_header,
                size_label: SharedString::from(d.size_label),
                disk_size_label: SharedString::from(d.disk_size_label),
                speed_label: SharedString::from(d.speed_label),
                accuracy_label: SharedString::from(d.accuracy_label),
                requires_label: SharedString::from(d.requires_label),
                streaming: d.streaming,
                state: SharedString::from(state_str),
                status_label: SharedString::from(d.status_label),
                error_message: SharedString::from(d.error_message),
                installed,
                downloading,
                verifying,
                active,
                corrupt,
                recommended: d.recommended,
                experimental: d.experimental,
                progress: d.progress,
                can_activate: d.can_activate,
                can_delete: d.can_delete,
            }
        })
        .collect();
    let hb_w = hub_w.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(hub) = hb_w.upgrade() {
            hub.set_models_loading(false);
            hub.set_models(ModelRc::new(VecModel::from(items)));
        }
    });
}

fn mark_model_downloading_on_ui(hub: &HubWindow, model_id: &str) {
    use slint::Model;
    let model = hub.get_models();
    let count = model.row_count();
    if count == 0 {
        return;
    }
    let mut updated = Vec::with_capacity(count);
    let mut changed = false;
    for i in 0..count {
        if let Some(mut item) = model.row_data(i) {
            if item.id.as_str() == model_id && !item.downloading {
                item.downloading = true;
                item.state = SharedString::from("downloading");
                item.status_label = SharedString::from("Downloading 0%");
                item.error_message = SharedString::from("");
                item.progress = 0.0;
                changed = true;
            }
            updated.push(item);
        }
    }
    if changed {
        hub.set_models(ModelRc::new(VecModel::from(updated)));
    }
}

fn set_settings_feedback(hub: &HubWindow, msg: impl Into<SharedString>, is_error: bool) {
    hub.set_settings_feedback_error(is_error);
    hub.set_settings_feedback(msg.into());
}

fn truncate_overlay_error(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn to_history_item(r: HistoryRecord, playing_id: Option<&str>) -> HistoryItem {
    let playing = playing_id == Some(r.id.as_str());
    let display = r.edited_text.unwrap_or(r.final_text);
    HistoryItem {
        id: SharedString::from(r.id),
        text: SharedString::from(display),
        asr_text: SharedString::from(r.asr_text),
        app_name: SharedString::from(r.app),
        timestamp: SharedString::from(format_timestamp_ms(r.created_at)),
        short_time: SharedString::from(format_short_time_ms(r.created_at)),
        asr_engine: SharedString::from(r.asr_engine),
        llm_engine: SharedString::from(r.llm_engine),
        engine_tag: SharedString::from(""),
        latency_label: SharedString::from(format!("{} ms", r.lat_total_ms)),
        words: r.words as i32,
        archived: r.archived,
        has_audio: r.audio_opus.is_some(),
        playing,
    }
}

fn set_playing_clip_on_model(hub: &HubWindow, playing_id: Option<&str>) {
    use slint::Model;
    let model = hub.get_history_items();
    let count = model.row_count();
    let mut updated = Vec::with_capacity(count);
    for i in 0..count {
        if let Some(mut item) = model.row_data(i) {
            item.playing = playing_id == Some(item.id.as_str());
            updated.push(item);
        }
    }
    hub.set_history_items(ModelRc::new(VecModel::from(updated)));
}

fn apply_hotkey_keycaps(
    hub: &HubWindow,
    overlay: Option<&OverlayWindow>,
    hotkeys: &agam_core::HotkeyConfig,
) {
    let ptt_caps = parse_shortcut_keycaps(&hotkeys.push_to_talk);
    let label = format_shortcut_display(&hotkeys.push_to_talk);
    hub.set_shortcut_keycaps(strings_model(&ptt_caps));
    hub.set_shortcut_label(SharedString::from(&label));
    hub.set_shortcut_preset_index(binding_to_preset_index(&hotkeys.push_to_talk));
    hub.set_hk_ptt_keycaps(strings_model(&ptt_caps));
    hub.set_hk_hands_free_keycaps(strings_model(&parse_shortcut_keycaps(&hotkeys.hands_free)));
    hub.set_hk_polish_keycaps(strings_model(&parse_shortcut_keycaps(&hotkeys.polish)));
    hub.set_hk_scratchpad_keycaps(strings_model(&parse_shortcut_keycaps(&hotkeys.scratchpad)));
    hub.set_hk_cancel_keycaps(strings_model(&parse_shortcut_keycaps(&hotkeys.cancel)));
    if let Some(ov) = overlay {
        ov.set_shortcut_label(SharedString::from(&label));
    }
}

/// Check only boolean presence of API keys in OS keychain — never read or expose secret values.
fn refresh_keychain_flags(platform: Option<&dyn Platform>, hub: &HubWindow) {
    let has_key = |name: &str| -> bool {
        platform
            .and_then(|p| p.keychain().get_secret(name).ok().flatten())
            .is_some()
    };
    hub.set_key_openai_saved(has_key("openai_compat_api_key"));
    hub.set_key_gemini_saved(has_key("gemini_api_key"));
    hub.set_key_cloud_asr_saved(has_key("cloud_asr_api_key"));
}

fn stop_onboarding_listeners(state: &Arc<Mutex<UiState>>) {
    let mut st = state.lock().expect("state");
    st.hub_visible = false;
    st.mic_probe_cancel.store(true, Ordering::Release);
    st.step4_listener_cancel.store(true, Ordering::Release);
    st.step6_listener_cancel.store(true, Ordering::Release);
    st.onboarding.clear_pressed_keys();
    st.audio_level = 0.0;
}

fn sync_onboarding_banner(state: &Arc<Mutex<UiState>>, hub: &HubWindow) {
    let (skipped, done_count, step) = {
        let st = state.lock().expect("state");
        (
            st.onboarding.should_show_resume_banner(),
            st.onboarding.completed_steps_count() as i32,
            i32::from(st.onboarding.current_step),
        )
    };
    hub.set_onboarding_skipped(skipped);
    hub.set_onboarding_completed_steps(done_count);
    hub.set_onboarding_total_steps(i32::from(crate::onboarding_vm::ONBOARDING_TOTAL_STEPS));
    hub.set_onboarding_step(step);
}

fn sync_onboarding_full(state: &Arc<Mutex<UiState>>, catalog: &ModelCatalog, hub: &HubWindow) {
    use crate::models_vm::parse_shortcut_keycaps;
    use crate::onboarding_vm::{
        OnboardingStepSummary, language_options_from_catalog, practice_phrases_for_language,
        recommend_model_for_language, recommended_model_card,
    };
    use agam_core::config::OnboardingStepStatus;

    let langs = language_options_from_catalog(catalog);
    let lang_labels: Vec<String> = langs.iter().map(|l| l.label.clone()).collect();
    let lang_codes: Vec<String> = langs.iter().map(|l| l.code.clone()).collect();

    let (
        step,
        can_continue,
        can_skip_step,
        helper,
        selected_lang,
        dl_err,
        mic_speech_ms,
        mic_verified,
        mic_err,
        shortcut_verified,
        ptt_binding,
        pressed_caps,
        practice_text,
        practice_words,
        step2_done,
        step5_done,
        step6_done,
        step6_skipped,
        ext_target,
        prompt_copied,
        summaries,
    ) = {
        let st = state.lock().expect("state");
        let ob = &st.onboarding;
        let ptt = st.config.hotkeys.push_to_talk.clone();
        let caps = parse_shortcut_keycaps(&ptt)
            .into_iter()
            .map(|label| OnboardingKeycapItem {
                lit: ob.is_keycap_pressed(&label),
                label: SharedString::from(label),
            })
            .collect::<Vec<_>>();
        (
            ob.current_step,
            ob.can_continue(),
            ob.can_skip_current_step(),
            ob.continue_helper_text().to_string(),
            ob.selected_language.clone(),
            ob.model_download_error.clone(),
            ob.mic_speech_ms.min(i32::MAX as u64) as i32,
            ob.step_status(3) == OnboardingStepStatus::Done,
            ob.mic_error.clone(),
            ob.step_status(4) == OnboardingStepStatus::Done,
            ptt,
            caps,
            ob.practice_text.clone(),
            ob.practice_word_count as i32,
            ob.step_status(2) == OnboardingStepStatus::Done,
            ob.step_status(5) == OnboardingStepStatus::Done,
            ob.step_status(6) == OnboardingStepStatus::Done,
            ob.step_status(6) == OnboardingStepStatus::Skipped,
            ob.external_app_target.clone().unwrap_or_default(),
            ob.prompt_copied,
            ob.summaries(),
        )
    };
    let _ = ptt_binding;

    let lang_idx = langs
        .iter()
        .position(|l| l.code == selected_lang)
        .unwrap_or(0) as i32;
    let rec_card =
        recommend_model_for_language(catalog, &selected_lang).map(recommended_model_card);
    let phrases: Vec<String> = practice_phrases_for_language(&selected_lang)
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let summary_items: Vec<OnboardingStepSummaryItem> = summaries
        .into_iter()
        .map(|s: OnboardingStepSummary| OnboardingStepSummaryItem {
            step: i32::from(s.step),
            title: SharedString::from(s.title),
            status: SharedString::from(match s.status {
                OnboardingStepStatus::Done => "done",
                OnboardingStepStatus::Skipped => "skipped",
                OnboardingStepStatus::Pending => "pending",
            }),
            detail: SharedString::from(s.detail),
        })
        .collect();
    let all_core_done = (1..=5).all(|n| {
        state.lock().expect("state").onboarding.step_status(n) == OnboardingStepStatus::Done
    });

    hub.set_onboarding_step(i32::from(step));
    hub.set_onboarding_can_continue(can_continue);
    hub.set_onboarding_can_skip_step(can_skip_step);
    hub.set_onboarding_helper_text(SharedString::from(helper));
    hub.set_onboarding_all_core_done(all_core_done);
    hub.set_onboarding_language_labels(strings_model(&lang_labels));
    hub.set_onboarding_language_codes(strings_model(&lang_codes));
    hub.set_onboarding_selected_language_index(lang_idx);
    hub.set_onboarding_selected_language_code(SharedString::from(selected_lang));
    if let Some(card) = rec_card {
        hub.set_onboarding_rec_model_id(SharedString::from(card.id));
        hub.set_onboarding_rec_model_name(SharedString::from(card.display_name));
        hub.set_onboarding_rec_model_size(SharedString::from(card.size_label));
        hub.set_onboarding_rec_model_speed(SharedString::from(card.speed_label));
        hub.set_onboarding_rec_model_languages(SharedString::from(card.languages_label));
        hub.set_onboarding_rec_model_on_device(card.on_device);
        hub.set_onboarding_rec_model_streaming(card.streaming);
    }
    hub.set_onboarding_step2_done(step2_done);
    hub.set_onboarding_model_download_error(SharedString::from(dl_err));
    hub.set_onboarding_mic_speech_ms(mic_speech_ms);
    hub.set_onboarding_mic_verified(mic_verified);
    hub.set_onboarding_mic_error(SharedString::from(mic_err));
    hub.set_onboarding_live_keycaps(ModelRc::new(VecModel::from(pressed_caps)));
    hub.set_onboarding_shortcut_verified(shortcut_verified);
    hub.set_onboarding_practice_phrases(strings_model(&phrases));
    hub.set_onboarding_practice_text(SharedString::from(practice_text));
    hub.set_onboarding_practice_word_count(practice_words);
    hub.set_onboarding_step5_done(step5_done);
    hub.set_onboarding_step6_done(step6_done);
    hub.set_onboarding_step6_skipped(step6_skipped);
    hub.set_onboarding_external_app_target(SharedString::from(ext_target));
    hub.set_onboarding_prompt_copied(prompt_copied);
    hub.set_onboarding_step_summaries(ModelRc::new(VecModel::from(summary_items)));
}

fn persist_onboarding_config(
    cfg: Config,
    paths: &AppPaths,
    store: &Store,
    state: &Arc<Mutex<UiState>>,
    hub_w: &Weak<HubWindow>,
    rt: &tokio::runtime::Handle,
) {
    if let Some(hub) = hub_w.upgrade() {
        sync_onboarding_banner(state, &hub);
        hub.set_current_tab(0);
    }
    let path = paths.config_file.clone();
    let store = store.clone();
    let state = Arc::clone(state);
    let hb = hub_w.clone();
    rt.spawn(async move {
        if let Err(e) = cfg.save(&path) {
            warn!(error = %e, "failed to persist onboarding state");
        }
        refresh_home(&store, &state, &hb).await;
        let _ = refresh_history(&store, &state, &hb, None, false).await;
    });
}

fn set_dict_feedback(hub_w: &Weak<HubWindow>, msg: &str, is_error: bool) {
    let hb_w = hub_w.clone();
    let msg_s = msg.to_string();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(hub) = hb_w.upgrade() {
            hub.set_dict_feedback_error(is_error);
            hub.set_dict_feedback(SharedString::from(msg_s));
        }
    });
}

fn strings_model(items: &[String]) -> ModelRc<SharedString> {
    let mapped: Vec<SharedString> = items.iter().map(SharedString::from).collect();
    ModelRc::new(VecModel::from(mapped))
}

fn trigger_explicit_quit(
    quit_flag: &Arc<AtomicBool>,
    engine: &EngineHandle,
    rt: &tokio::runtime::Handle,
) {
    quit_flag.store(true, Ordering::Release);
    let eng = engine.clone();
    rt.spawn(async move {
        let _ = eng.send(EngineCommand::Shutdown).await;
    });
    let _ = slint::quit_event_loop();
}

async fn refresh_engine_readiness(
    engine: &EngineHandle,
    state: &Arc<Mutex<UiState>>,
    hub_w: &Weak<HubWindow>,
    overlay_w: &Weak<OverlayWindow>,
) {
    let Ok(status) = engine.status().await else {
        return;
    };
    let streaming = {
        let mut st = state.lock().expect("state");
        st.active_asr = status.active_asr.clone();
        st.active_llm = status.active_llm.clone();
        let streaming = status.active_asr_streaming && st.config.asr.streaming_partials;
        st.active_asr_streaming = streaming;
        streaming
    };
    let ready = status.asr_available;
    let asr = status.active_asr;
    let llm = status.active_llm;
    let msg = if ready {
        String::new()
    } else {
        "No speech model installed".to_string()
    };
    let hb_w = hub_w.clone();
    let ov_w = overlay_w.clone();
    let _ = slint::invoke_from_event_loop(move || {
        trigger_main_thread_sync();
        if let Some(hub) = hb_w.upgrade() {
            hub.set_active_asr(SharedString::from(asr));
            hub.set_active_llm(SharedString::from(llm));
            hub.set_asr_ready(ready);
            hub.set_step1_done(ready);
            hub.set_asr_setup_message(SharedString::from(msg));
        }
        if let Some(ov) = ov_w.upgrade() {
            ov.set_streaming_enabled(streaming);
        }
    });
}
