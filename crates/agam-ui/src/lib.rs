//! Agam desktop UI layer built with Slint, `tray-icon`, and `rodio`.

pub mod icons;
pub mod models_vm;
pub mod overlay_pos;
pub mod sounds;
pub mod tray;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agam_core::{
    AgamEvent, AppPaths, BackendKind, Config, DictationMode, DictationState, PasteOutcome, Result,
};
use agam_engine::{EngineCommand, EngineHandle};
use agam_models::{ModelCatalog, ModelManager, ModelStatus};
use agam_platform::Platform;
use agam_store::{
    DictionaryEntry, HistoryFilter, HistoryRecord, NoteRecord, Store, day_string_from_ms, now_ms,
};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel, Weak};
use tracing::{debug, info, warn};

use crate::icons::TrayVisualState;
use crate::models_vm::{
    DEFAULT_ASR_BACKENDS, DEFAULT_LLM_BACKENDS, compute_wave_bars, current_greeting, format_bytes,
    format_count, format_duration_ms, format_engine_tag, format_short_time_ms,
    format_shortcut_display, format_time_saved, format_timestamp_ms, index_to_retention,
    map_dictation_state, model_kind_label, model_status_info, parse_shortcut_keycaps,
    permission_label, retention_to_index,
};
use crate::sounds::{SoundCue, SoundPlayer};
use crate::tray::{SystemTray, TrayAction};

pub use agam_core;
pub use agam_engine;
pub use agam_models;
pub use agam_platform;
pub use agam_store;

slint::include_modules!();

const OVERLAY_TITLE: &str = "Agam Overlay";
const OVERLAY_LOGICAL_W: f32 = 248.0;
const OVERLAY_LOGICAL_H: f32 = 48.0;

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
            asr_backends: DEFAULT_ASR_BACKENDS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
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
    pub active_llm: String,
    pub is_active: bool,
    pub is_recording: bool,
    pub paused: bool,
    pub audio_level: f32,
    pub wave_phase: f32,
    pub suggestions: Vec<(String, String)>,
    pub model_progress: HashMap<String, ModelStatus>,
    pub mic_tested: bool,
    pub first_dictation_done: bool,
    pub dark_mode: bool,
    pub hydrated_tabs: HashSet<i32>,
}

impl UiState {
    pub fn from_config(config: Config) -> Self {
        let active_asr = config.asr.default.clone();
        let active_llm = config.llm.default.clone();
        let mut hydrated_tabs = HashSet::new();
        hydrated_tabs.insert(0);
        Self {
            config,
            active_asr,
            active_llm,
            is_active: false,
            is_recording: false,
            paused: false,
            audio_level: 0.0,
            wave_phase: 0.0,
            suggestions: Vec::new(),
            model_progress: HashMap::new(),
            mic_tested: false,
            first_dictation_done: false,
            dark_mode: false,
            hydrated_tabs,
        }
    }

    pub fn engine_summary(&self) -> String {
        let asr_short = format_engine_tag(&self.active_asr, None);
        format!("{asr_short} · {}", self.active_llm)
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
    pub runtime: tokio::runtime::Handle,
}

/// Owns the Slint windows, system tray, sound player, and reactive engine bridge.
pub struct UiApp {
    overlay: OverlayWindow,
    hub: HubWindow,
    sounds: SoundPlayer,
    tray: Option<Rc<std::cell::RefCell<SystemTray>>>,
    state: Arc<Mutex<UiState>>,
    ui_config: UiConfig,
    paths: AppPaths,
    engine: EngineHandle,
    store: Store,
    catalog: ModelCatalog,
    model_manager: Option<Arc<ModelManager>>,
    platform: Option<Arc<dyn Platform>>,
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
            match SystemTray::new(
                &ctx.ui_config.asr_backends,
                &ctx.app_config.asr.default,
                &ctx.ui_config.llm_backends,
                &ctx.app_config.llm.default,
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
            ui_config: ctx.ui_config,
            paths: ctx.paths,
            engine: ctx.engine,
            store: ctx.store,
            catalog: ctx.catalog,
            model_manager: ctx.model_manager,
            platform: ctx.platform,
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
            .set_greeting(SharedString::from(current_greeting()));
        self.hub
            .set_engine_summary(SharedString::from(st.engine_summary()));
        let keycaps = parse_shortcut_keycaps(&cfg.hotkeys.push_to_talk);
        let shortcut_label = format_shortcut_display(&cfg.hotkeys.push_to_talk);
        self.hub.set_shortcut_keycaps(strings_model(&keycaps));
        self.hub
            .set_shortcut_label(SharedString::from(&shortcut_label));
        self.overlay
            .set_shortcut_label(SharedString::from(&shortcut_label));
        self.hub.set_dark_mode(st.dark_mode);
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

        self.overlay.set_pill_state(SharedString::from("idle"));
        self.overlay.set_status_text(SharedString::from("Ready"));
        self.overlay.set_show_cancel(false);

        if let Some(plat) = &self.platform
            && let Ok(perms) = plat.permissions()
        {
            self.hub
                .set_perm_mic(SharedString::from(permission_label(perms.microphone)));
            self.hub
                .set_perm_accessibility(SharedString::from(permission_label(perms.accessibility)));
            self.hub
                .set_perm_screen_audio(SharedString::from(permission_label(
                    perms.screen_audio_capture,
                )));
            self.hub
                .set_step1_done(perms.microphone == agam_platform::PermissionStatus::Granted);
        }

        let bar_model = VecModel::from(compute_wave_bars(0.0, 0.0, 9));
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
            self.overlay.on_pill_clicked(move || {
                if let Some(hub) = hub_weak.upgrade() {
                    let _ = hub.show();
                }
            });
        }

        // Dark mode toggle (updates Theme + Win32 DWM title bar)
        {
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            self.hub.on_toggle_dark_mode(move |dark| {
                {
                    let mut st = state.lock().expect("state");
                    st.dark_mode = dark;
                }
                if let Some(hub) = hub_weak.upgrade() {
                    hub.set_dark_mode(dark);
                    hub.global::<Theme>().set_dark_mode(dark);
                    let styled = overlay_pos::style_hub_window_themed("Agam", dark);
                    debug!(dark, styled, "updated hub title-bar theme");
                }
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
                    hub.set_settings_sub_tab(1);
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

        // Polish trigger
        {
            let engine = self.engine.clone();
            let rt = self.runtime.clone();
            self.hub.on_trigger_polish(move || {
                let engine = engine.clone();
                rt.spawn(async move {
                    let _ = engine
                        .send(EngineCommand::StartCapture {
                            mode: DictationMode::Polish,
                        })
                        .await;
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

        // Play audio placeholder notice
        {
            let hub_weak = self.hub.as_weak();
            self.hub.on_play_audio(move |id| {
                if let Some(hub) = hub_weak.upgrade() {
                    hub.set_history_status(SharedString::from(format!(
                        "Audio clip queued for {id}"
                    )));
                }
            });
        }

        // Tab change lazily hydrates data on first visit and refreshes active Home tab
        // 0=Home (stats + history feed), 1=Dictionary, 2=Snippets, 3=Notes, 4=Meetings, 5=Settings, 6=Onboarding
        {
            let store = self.store.clone();
            let catalog = self.catalog.clone();
            let mgr = self.model_manager.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_tab_changed(move |tab| {
                let first_visit = {
                    let mut st = state.lock().expect("state");
                    st.hydrated_tabs.insert(tab)
                };
                if !first_visit && tab != 0 {
                    return;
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
                            refresh_home(&store, &hub_w).await;
                            refresh_history(&store, &hub_w, q_opt, archived).await;
                        }
                        1 | 2 => refresh_dictionary(&store, &state, &hub_w).await,
                        3 => refresh_notes(&store, &hub_w).await,
                        4 => refresh_meetings(&store, &hub_w).await,
                        5 => refresh_models(&catalog, mgr.as_deref(), &state, &hub_w).await,
                        _ => {}
                    }
                });
            });
        }

        // History callbacks (merged inside Home view)
        {
            let store = self.store.clone();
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
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    refresh_history(&store, &hub_w, q_opt, archived).await;
                });
            });
        }
        {
            let store = self.store.clone();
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
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    refresh_history(&store, &hub_w, q_opt, archived).await;
                });
            });
        }
        {
            let store = self.store.clone();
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
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    refresh_history(&store, &hub_w, q_opt, archived).await;
                });
            });
        }
        {
            let store = self.store.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_history_archive(move |id, archive| {
                let store = store.clone();
                let hub_w = hub_weak.clone();
                let id_s = id.to_string();
                rt.spawn(async move {
                    if let Err(e) = store.set_history_archived(id_s, archive).await {
                        warn!(error = %e, "failed to toggle history archive state");
                    }
                    refresh_history(&store, &hub_w, None, !archive).await;
                });
            });
        }
        {
            let store = self.store.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_history_delete(move |id| {
                let store = store.clone();
                let hub_w = hub_weak.clone();
                let id_s = id.to_string();
                rt.spawn(async move {
                    if let Err(e) = store.delete_history(id_s).await {
                        warn!(error = %e, "failed to delete history record");
                    }
                    refresh_history(&store, &hub_w, None, false).await;
                    refresh_home(&store, &hub_w).await;
                });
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
                        let msg = match store.upsert_dictionary(entry).await {
                            Ok(()) => "Saved entry.",
                            Err(e) => {
                                warn!(error = %e, "upsert_dictionary failed");
                                "Failed to save entry."
                            }
                        };
                        refresh_dictionary(&store, &state, &hub_w).await;
                        set_dict_feedback(&hub_w, msg);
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
                    let _ = store.delete_dictionary(p).await;
                    refresh_dictionary(&store, &state, &hub_w).await;
                    set_dict_feedback(&hub_w, "Deleted entry.");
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
                    {
                        let mut st = state.lock().expect("state");
                        st.suggestions.retain(|(sp, _)| sp != &p);
                    }
                    let _ = store.upsert_dictionary(DictionaryEntry::new(p, r)).await;
                    refresh_dictionary(&store, &state, &hub_w).await;
                    set_dict_feedback(&hub_w, "Accepted suggestion.");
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
                    if let Ok(Some(note)) = store.get_note(id_s).await {
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(hub) = hub_w.upgrade() {
                                hub.set_selected_note_id(SharedString::from(&note.id));
                                hub.set_note_title(SharedString::from(&note.title));
                                hub.set_note_content(SharedString::from(&note.content));
                                hub.set_note_feedback(SharedString::from(""));
                            }
                        });
                    }
                });
            });
        }
        {
            let store = self.store.clone();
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
                    refresh_notes(&store, &hub_w).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            if let Some(sid) = saved_id {
                                hub.set_selected_note_id(SharedString::from(sid));
                                hub.set_note_feedback(SharedString::from("Saved."));
                            } else {
                                hub.set_note_feedback(SharedString::from("Failed to save note."));
                            }
                        }
                    });
                });
            });
        }
        {
            let store = self.store.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_note_delete(move |id| {
                let id_s = id.to_string();
                if id_s.is_empty() {
                    return;
                }
                let store = store.clone();
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    let _ = store.soft_delete_note(id_s).await;
                    refresh_notes(&store, &hub_w).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            hub.set_selected_note_id(SharedString::from(""));
                            hub.set_note_title(SharedString::from(""));
                            hub.set_note_content(SharedString::from(""));
                            hub.set_note_feedback(SharedString::from("Deleted."));
                        }
                    });
                });
            });
        }

        // Meetings callbacks
        {
            let store = self.store.clone();
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_meeting_refresh(move || {
                let store = store.clone();
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    refresh_meetings(&store, &hub_w).await;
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
                        let msg = match store.rename_speaker(i64::from(speaker_id), label_s).await {
                            Ok(true) => "Speaker renamed.",
                            Ok(false) => "Speaker not found.",
                            Err(_) => "Failed to rename speaker.",
                        };
                        if !meeting_id.is_empty() {
                            load_meeting_detail(&store, &hub_w, &meeting_id).await;
                        }
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(hub) = hub_w.upgrade() {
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
            self.hub.on_meeting_export(move |id| {
                let id_s = id.to_string();
                let store = store.clone();
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    let msg = export_meeting_to_clipboard(&store, &id_s).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            hub.set_meeting_feedback(SharedString::from(msg));
                        }
                    });
                });
            });
        }

        // Settings callbacks
        {
            let engine = self.engine.clone();
            let rt = self.runtime.clone();
            self.hub.on_select_asr_backend(move |id| {
                let id_s = id.to_string();
                let engine = engine.clone();
                rt.spawn(async move {
                    let _ = engine
                        .send(EngineCommand::SwitchAsrBackend { id: id_s })
                        .await;
                });
            });
        }
        {
            let engine = self.engine.clone();
            let rt = self.runtime.clone();
            self.hub.on_select_llm_backend(move |id| {
                let id_s = id.to_string();
                let engine = engine.clone();
                rt.spawn(async move {
                    let _ = engine
                        .send(EngineCommand::SwitchLlmBackend { id: id_s })
                        .await;
                });
            });
        }
        {
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            self.hub.on_select_mic_device(move |dev| {
                let mut st = state.lock().expect("state");
                st.config.audio.device = if dev == "System Default" {
                    None
                } else {
                    Some(dev.to_string())
                };
                if let Some(hub) = hub_weak.upgrade() {
                    hub.set_active_mic(dev);
                }
            });
        }
        {
            let state = Arc::clone(&self.state);
            self.hub.on_select_retention(move |idx| {
                let mut st = state.lock().expect("state");
                st.config.retention = index_to_retention(idx);
            });
        }
        {
            let state = Arc::clone(&self.state);
            let sounds = self.sounds.clone();
            self.hub.on_toggle_sound_cues(move |enabled| {
                sounds.set_enabled(enabled);
                let mut st = state.lock().expect("state");
                st.config.audio.sound_cues = enabled;
            });
        }
        {
            let state = Arc::clone(&self.state);
            let platform = self.platform.clone();
            let hub_weak = self.hub.as_weak();
            self.hub.on_toggle_autostart(move |enabled| {
                {
                    let mut st = state.lock().expect("state");
                    st.config.launch_at_login = enabled;
                }
                if let Some(plat) = &platform {
                    let msg = match plat.autostart().set_enabled(enabled) {
                        Ok(()) => {
                            if enabled {
                                "Launch at login enabled."
                            } else {
                                "Launch at login disabled."
                            }
                        }
                        Err(_) => "Could not update launch-at-login setting.",
                    };
                    if let Some(hub) = hub_weak.upgrade() {
                        hub.set_settings_feedback(SharedString::from(msg));
                    }
                }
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
                let msg = match platform.as_ref() {
                    Some(plat) => match plat.keychain().set_secret(key.as_str(), v) {
                        Ok(()) => format!("Saved '{key}' in OS keychain."),
                        Err(e) => format!("Keychain error: {e}"),
                    },
                    None => "OS keychain unavailable in this mode.".into(),
                };
                if let Some(hub) = hub_weak.upgrade() {
                    hub.set_settings_feedback(SharedString::from(msg));
                }
            });
        }
        {
            let catalog = self.catalog.clone();
            let mgr = self.model_manager.clone();
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            let rt = self.runtime.clone();
            self.hub.on_download_model(move |id| {
                let Some(manager) = mgr.clone() else {
                    if let Some(hub) = hub_weak.upgrade() {
                        hub.set_settings_feedback(SharedString::from("Model manager unavailable."));
                    }
                    return;
                };
                let model_id = id.to_string();
                let catalog = catalog.clone();
                let state = Arc::clone(&state);
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    let (tx, mut rx) =
                        tokio::sync::mpsc::channel::<agam_models::DownloadProgress>(16);
                    let prog_state = Arc::clone(&state);
                    let prog_cat = catalog.clone();
                    let prog_hub = hub_w.clone();
                    let prog_mgr = Arc::clone(&manager);
                    let progress_task = tokio::spawn(async move {
                        while let Some(p) = rx.recv().await {
                            {
                                let mut st = prog_state.lock().expect("state");
                                st.model_progress.insert(
                                    p.model_id.clone(),
                                    ModelStatus::Downloading {
                                        downloaded: p.downloaded,
                                        total: p.total,
                                    },
                                );
                            }
                            refresh_models(&prog_cat, Some(&prog_mgr), &prog_state, &prog_hub)
                                .await;
                        }
                    });
                    let res = manager.download(&model_id, Some(tx), None).await;
                    let _ = progress_task.await;
                    {
                        let mut st = state.lock().expect("state");
                        st.model_progress.remove(&model_id);
                    }
                    refresh_models(&catalog, Some(&manager), &state, &hub_w).await;
                    let msg = match res {
                        Ok(_) => format!("Downloaded and verified '{model_id}'."),
                        Err(e) => format!("Download failed: {e}"),
                    };
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            hub.set_settings_feedback(SharedString::from(msg));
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
                let catalog = catalog.clone();
                let state = Arc::clone(&state);
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    let msg = match manager.status(&model_id).await {
                        Ok(ModelStatus::Installed { .. }) => {
                            format!("Model '{model_id}' integrity verified.")
                        }
                        Ok(ModelStatus::Corrupt { reason }) => {
                            format!("Model '{model_id}' corrupt: {reason}")
                        }
                        Ok(ModelStatus::Downloading { .. }) => {
                            format!("Model '{model_id}' download is in progress.")
                        }
                        Ok(ModelStatus::NotInstalled) => {
                            format!("Model '{model_id}' is not installed.")
                        }
                        Err(e) => format!("Verify failed: {e}"),
                    };
                    refresh_models(&catalog, Some(&manager), &state, &hub_w).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            hub.set_settings_feedback(SharedString::from(msg));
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
                        st.config.hotkeys.push_to_talk = hub.get_hk_ptt().to_string();
                        st.config.hotkeys.hands_free = hub.get_hk_hands_free().to_string();
                        st.config.hotkeys.polish = hub.get_hk_polish().to_string();
                        st.config.hotkeys.scratchpad = hub.get_hk_scratchpad().to_string();
                        st.config.hotkeys.cancel = hub.get_hk_cancel().to_string();
                        st.config.audio.sound_cues = hub.get_sound_cues();
                        st.config.launch_at_login = hub.get_launch_at_login();
                        st.config.retention =
                            index_to_retention(hub.get_selected_retention_index());
                        let keycaps = parse_shortcut_keycaps(&st.config.hotkeys.push_to_talk);
                        let label = format_shortcut_display(&st.config.hotkeys.push_to_talk);
                        hub.set_shortcut_keycaps(strings_model(&keycaps));
                        hub.set_shortcut_label(SharedString::from(&label));
                        if let Some(ov) = overlay_weak.upgrade() {
                            ov.set_shortcut_label(SharedString::from(&label));
                        }
                    }
                    st.config.clone()
                };
                let path = paths.config_file.clone();
                let engine = engine.clone();
                let hub_w = hub_weak.clone();
                rt.spawn(async move {
                    let msg = match cfg.save(&path) {
                        Ok(()) => {
                            let _ = engine
                                .send(EngineCommand::ReloadConfig(Box::new(cfg)))
                                .await;
                            format!("Settings saved to {}", path.display())
                        }
                        Err(e) => format!("Failed to save settings: {e}"),
                    };
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(hub) = hub_w.upgrade() {
                            hub.set_settings_feedback(SharedString::from(msg));
                        }
                    });
                });
            });
        }

        // Onboarding callbacks
        {
            let platform = self.platform.clone();
            let hub_weak = self.hub.as_weak();
            self.hub.on_check_permissions(move || {
                if let (Some(plat), Some(hub)) = (&platform, hub_weak.upgrade())
                    && let Ok(perms) = plat.permissions()
                {
                    hub.set_perm_mic(SharedString::from(permission_label(perms.microphone)));
                    hub.set_perm_accessibility(SharedString::from(permission_label(
                        perms.accessibility,
                    )));
                    hub.set_perm_screen_audio(SharedString::from(permission_label(
                        perms.screen_audio_capture,
                    )));
                    hub.set_step1_done(
                        perms.microphone == agam_platform::PermissionStatus::Granted,
                    );
                }
            });
        }
        {
            let state = Arc::clone(&self.state);
            let hub_weak = self.hub.as_weak();
            self.hub.on_test_mic(move || {
                let mut st = state.lock().expect("state");
                st.mic_tested = true;
                if let Some(hub) = hub_weak.upgrade() {
                    hub.set_step2_done(true);
                    hub.set_mic_level(0.62);
                }
            });
        }
    }

    /// Launch lazy startup hydration, event-driven tray dispatch, recording-only
    /// waveform animation timer, and run the Slint event loop (zero idle polling!).
    pub fn run(self) -> Result<()> {
        // Hydrate ONLY Home stats + recent History on startup when Hub is opened.
        // All secondary tabs hydrate lazily on first open.
        if self.ui_config.open_hub_on_start {
            let store = self.store.clone();
            let hub_w = self.hub.as_weak();
            self.runtime.spawn(async move {
                refresh_home(&store, &hub_w).await;
                refresh_history(&store, &hub_w, None, false).await;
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
            let rt_handle = self.runtime.clone();

            self.runtime.spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(ev) => {
                            handle_engine_event(
                                ev, &overlay_w, &hub_w, &state, &sounds, &store, &rt_handle,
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
            let engine_ev = self.engine.clone();
            let hub_ev = self.hub.as_weak();
            let store_ev = self.store.clone();
            let rt_ev = self.runtime.clone();

            t.borrow().install_event_handler(move |action| {
                let state_ev = Arc::clone(&state_ev);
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
                    TrayAction::OpenHub => {
                        if let Some(hub) = hub_ev.upgrade() {
                            let _ = hub.show();
                            let dark = state_ev.lock().expect("state").dark_mode;
                            let _ = overlay_pos::style_hub_window_themed("Agam", dark);
                            let hb = hub_ev.clone();
                            let st_clone = store_ev.clone();
                            rt_ev.spawn(async move {
                                refresh_home(&st_clone, &hb).await;
                                refresh_history(&st_clone, &hb, None, false).await;
                            });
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
                        let eng = engine_ev.clone();
                        rt_ev.spawn(async move {
                            let _ = eng.send(EngineCommand::Shutdown).await;
                        });
                        let _ = slint::quit_event_loop();
                    }
                });
            });
        }

        // Recording-only waveform timer + dirty-checked tray sync hook.
        // Zero timer wakeups while idle!
        let wave_timer = Rc::new(Timer::default());
        let wave_timer_hook = Rc::clone(&wave_timer);
        let state_sync = Arc::clone(&self.state);
        let ov_sync = self.overlay.as_weak();
        let tray_sync = tray_ref.clone();

        MAIN_THREAD_SYNC.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move || {
                let (recording, active, paused, asr, llm, level, phase) = {
                    let st = state_sync.lock().expect("state");
                    (
                        st.is_recording,
                        st.is_active,
                        st.paused,
                        st.active_asr.clone(),
                        st.active_llm.clone(),
                        st.audio_level,
                        st.wave_phase,
                    )
                };

                if let Some(t) = &tray_sync {
                    let mut tray = t.borrow_mut();
                    tray.set_dictating(active);
                    tray.set_paused(paused);
                    tray.set_active_asr(&asr);
                    tray.set_active_llm(&llm);
                    let (vis, tip) = if recording {
                        (TrayVisualState::Listening, "Agam — Listening")
                    } else if active {
                        (TrayVisualState::Processing, "Agam — Processing")
                    } else if paused {
                        (TrayVisualState::Idle, "Agam — Paused")
                    } else {
                        (TrayVisualState::Idle, "Agam — Idle")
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
                                        compute_wave_bars(lvl, ph, 9),
                                    )));
                                }
                            },
                        );
                    } else if let Some(ov) = ov_sync.upgrade() {
                        ov.set_wave_bars(ModelRc::new(VecModel::from(compute_wave_bars(
                            level, phase, 9,
                        ))));
                    }
                } else if wave_timer_hook.running() {
                    wave_timer_hook.stop();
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
        if enable_overlay {
            if let Err(e) = self.overlay.show() {
                warn!(error = %e, "failed to show Overlay window");
            } else {
                info!("Overlay window show() requested");
                let scale = self.overlay.window().scale_factor();
                let configured = overlay_pos::position_and_configure_overlay(
                    OVERLAY_TITLE,
                    OVERLAY_LOGICAL_W,
                    OVERLAY_LOGICAL_H,
                    scale,
                );
                debug!(configured, scale, "initial overlay positioning attempt");
            }
        }

        // Ensure both windows are actually mapped once the Slint event loop is active
        // (works around winit Windows occasionally leaving a secondary window hidden on startup),
        // and position/configure the overlay bottom-center with WS_EX_NOACTIVATE.
        let hub_show_w = self.hub.as_weak();
        let overlay_show_w = self.overlay.as_weak();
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
            if enable_overlay && let Some(ov) = overlay_show_w.upgrade() {
                let vis = ov.window().is_visible();
                info!(visible = vis, "Overlay window post-start visibility check");
                if !vis {
                    let _ = ov.hide();
                    if let Err(e) = ov.show() {
                        warn!(error = %e, "Overlay window retry show() failed");
                    }
                }
                let scale = ov.window().scale_factor();
                let configured = overlay_pos::position_and_configure_overlay(
                    OVERLAY_TITLE,
                    OVERLAY_LOGICAL_W,
                    OVERLAY_LOGICAL_H,
                    scale,
                );
                info!(
                    configured,
                    scale, "Overlay window post-start position/style applied"
                );
                ov.window().request_redraw();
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

fn handle_engine_event(
    ev: AgamEvent,
    overlay_w: &Weak<OverlayWindow>,
    hub_w: &Weak<HubWindow>,
    state: &Arc<Mutex<UiState>>,
    sounds: &SoundPlayer,
    store: &Store,
    rt: &tokio::runtime::Handle,
) {
    match ev {
        AgamEvent::StateChanged { state: dstate, .. } => {
            let (pill_state, label, _tray_vis) = map_dictation_state(&dstate);
            let active = dstate.is_active();
            let recording = matches!(dstate, DictationState::Recording);
            {
                let mut st = state.lock().expect("state");
                st.is_active = active;
                st.is_recording = recording;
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
            let _ = slint::invoke_from_event_loop(move || {
                trigger_main_thread_sync();
                if let Some(ov) = ov_w.upgrade() {
                    ov.set_pill_state(SharedString::from(pill_state));
                    ov.set_status_text(SharedString::from(&label));
                    ov.set_show_cancel(active);
                    if !active {
                        ov.set_partial_text(SharedString::from(""));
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
            let store = store.clone();
            let hb_w = hub_w.clone();
            rt.spawn(async move {
                refresh_home(&store, &hb_w).await;
                refresh_history(&store, &hb_w, None, false).await;
            });
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ov) = ov_w.upgrade() {
                    ov.set_pill_state(SharedString::from("done"));
                    ov.set_partial_text(SharedString::from(final_text));
                    ov.set_show_cancel(false);
                }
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
            let text = format!("{stage}: {message}");
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ov) = ov_w.upgrade() {
                    ov.set_pill_state(SharedString::from("error"));
                    ov.set_status_text(SharedString::from(&text));
                    ov.set_show_cancel(false);
                }
                if let Some(hub) = hb_w.upgrade() {
                    hub.set_state_label(SharedString::from(&text));
                }
            });
        }
        AgamEvent::BackendSwitched { kind, id } => {
            let summary = {
                let mut st = state.lock().expect("state");
                match kind {
                    BackendKind::Asr => {
                        st.active_asr = id.clone();
                        st.config.asr.default = id.clone();
                    }
                    BackendKind::Llm => {
                        st.active_llm = id.clone();
                        st.config.llm.default = id.clone();
                    }
                    BackendKind::Vad => {}
                }
                st.engine_summary()
            };
            let hb_w = hub_w.clone();
            let _ = slint::invoke_from_event_loop(move || {
                trigger_main_thread_sync();
                if let Some(hub) = hb_w.upgrade() {
                    match kind {
                        BackendKind::Asr => hub.set_active_asr(SharedString::from(&id)),
                        BackendKind::Llm => hub.set_active_llm(SharedString::from(&id)),
                        BackendKind::Vad => {}
                    }
                    hub.set_engine_summary(SharedString::from(summary));
                }
            });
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
            let mut st = state.lock().expect("state");
            st.model_progress
                .insert(model_id, ModelStatus::Downloading { downloaded, total });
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

async fn refresh_home(store: &Store, hub_w: &Weak<HubWindow>) {
    let today = day_string_from_ms(now_ms());
    let from_30 = day_string_from_ms(now_ms() - 30 * 24 * 60 * 60 * 1000);
    let today_words = store
        .query_stats_range(&today, &today)
        .await
        .ok()
        .and_then(|v| v.first().map(|d| d.words))
        .unwrap_or(0);
    let totals = store.stats_totals(from_30, today).await.ok();
    let greeting = current_greeting();

    let hb_w = hub_w.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(hub) = hb_w.upgrade() {
            hub.set_greeting(SharedString::from(greeting));
            hub.set_words_today(SharedString::from(format_count(today_words)));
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
    hub_w: &Weak<HubWindow>,
    query: Option<String>,
    archived: bool,
) {
    let page = store
        .list_history(HistoryFilter {
            query,
            archived: Some(archived),
            limit: 200,
            ..Default::default()
        })
        .await;
    if let Ok(page) = page {
        let items: Vec<HistoryItem> = page.items.into_iter().map(to_history_item).collect();
        let hb_w = hub_w.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(hub) = hb_w.upgrade() {
                hub.set_history_items(ModelRc::new(VecModel::from(items)));
            }
        });
    }
}

async fn refresh_dictionary(store: &Store, state: &Arc<Mutex<UiState>>, hub_w: &Weak<HubWindow>) {
    let all = store.list_dictionary(false).await.unwrap_or_default();
    let mut dict_items = Vec::new();
    let mut snippet_items = Vec::new();
    for entry in all {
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
            hub.set_dictionary_entries(ModelRc::new(VecModel::from(dict_items)));
            hub.set_snippet_entries(ModelRc::new(VecModel::from(snippet_items)));
            hub.set_suggestions(ModelRc::new(VecModel::from(sugs)));
        }
    });
}

async fn refresh_notes(store: &Store, hub_w: &Weak<HubWindow>) {
    let notes = store.list_notes(false, 200).await.unwrap_or_default();
    let items: Vec<NoteItem> = notes
        .into_iter()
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
            hub.set_notes(ModelRc::new(VecModel::from(items)));
        }
    });
}

async fn refresh_meetings(store: &Store, hub_w: &Weak<HubWindow>) {
    let meetings = store.list_meetings(100).await.unwrap_or_default();
    let items: Vec<MeetingListItem> = meetings
        .into_iter()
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

async fn export_meeting_to_clipboard(store: &Store, id: &str) -> String {
    let Ok(Some(m)) = store.get_meeting(id).await else {
        return "Meeting not found.".into();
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

    match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(md)) {
        Ok(()) => "Exported meeting Markdown to clipboard.".into(),
        Err(_) => "Could not copy Markdown to clipboard.".into(),
    }
}

async fn refresh_models(
    catalog: &ModelCatalog,
    manager: Option<&ModelManager>,
    state: &Arc<Mutex<UiState>>,
    hub_w: &Weak<HubWindow>,
) {
    let progress_overrides = state.lock().expect("state").model_progress.clone();
    let mut items = Vec::with_capacity(catalog.all().len());
    for spec in catalog.all() {
        let status = if let Some(ov) = progress_overrides.get(&spec.id) {
            ov.clone()
        } else if let Some(mgr) = manager {
            mgr.status(&spec.id)
                .await
                .unwrap_or(ModelStatus::NotInstalled)
        } else {
            ModelStatus::NotInstalled
        };
        let (status_label, installed, downloading, corrupt, progress) = model_status_info(&status);
        items.push(ModelItem {
            id: SharedString::from(&spec.id),
            display_name: SharedString::from(&spec.display_name),
            kind_label: SharedString::from(model_kind_label(spec.kind)),
            size_label: SharedString::from(format_bytes(spec.size_bytes)),
            status_label: SharedString::from(status_label),
            installed,
            downloading,
            corrupt,
            recommended: spec.recommended,
            progress,
        });
    }
    let hb_w = hub_w.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(hub) = hb_w.upgrade() {
            hub.set_models(ModelRc::new(VecModel::from(items)));
        }
    });
}

fn to_history_item(r: HistoryRecord) -> HistoryItem {
    let display = r.edited_text.unwrap_or(r.final_text);
    let engine_tag = format_engine_tag(&r.asr_engine, Some(r.lat_total_ms));
    HistoryItem {
        id: SharedString::from(r.id),
        text: SharedString::from(display),
        asr_text: SharedString::from(r.asr_text),
        app_name: SharedString::from(r.app),
        timestamp: SharedString::from(format_timestamp_ms(r.created_at)),
        short_time: SharedString::from(format_short_time_ms(r.created_at)),
        asr_engine: SharedString::from(r.asr_engine),
        llm_engine: SharedString::from(r.llm_engine),
        engine_tag: SharedString::from(engine_tag),
        latency_label: SharedString::from(format!("{} ms", r.lat_total_ms)),
        words: r.words as i32,
        archived: r.archived,
        has_audio: r.audio_opus.is_some(),
    }
}

fn set_dict_feedback(hub_w: &Weak<HubWindow>, msg: &str) {
    let hb_w = hub_w.clone();
    let msg_s = msg.to_string();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(hub) = hb_w.upgrade() {
            hub.set_dict_feedback(SharedString::from(msg_s));
        }
    });
}

fn strings_model(items: &[String]) -> ModelRc<SharedString> {
    let mapped: Vec<SharedString> = items.iter().map(SharedString::from).collect();
    ModelRc::new(VecModel::from(mapped))
}
