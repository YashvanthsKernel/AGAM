use std::sync::Arc;
use std::time::{Duration, Instant};

use agam_asr::{AsrOptions, BackendId, BackendRegistry, StreamingSession};
use agam_audio::{AudioCapture, AudioCaptureStream, AudioFrame, LoopbackCapture, Vad, VadFramer};
use agam_core::{
    AgamEvent, AppContext, BackendKind, Config, DictationMode, DictationState, PasteOutcome,
    PolishStatus, TextBoxInfo,
};
use agam_llm::guardrails::{
    MAX_LENGTH_DEVIATION_RATIO, strip_thinking_tags, within_length_guardrail,
};
use agam_llm::{PolishRequest, RefineRequest, RefinerRegistry};
use agam_meeting::{
    AcousticEmbedder, AudioChannel, ChunkedRecorder, DiarizationConfig, Diarizer, MeetingDetector,
    MeetingState, ProcessObservation, RecorderConfig, finalize_meeting,
};
use agam_platform::{HotkeyBinding, HotkeyEvent, HotkeyKind, InsertStrategy, Platform};
use agam_store::{
    DictionaryEntry as StoreDictionaryEntry, HistoryRecord, MeetingRecord, NoteRecord,
    PolishRecord, Store, count_words, now_ms,
};
use agam_text::TextProcessor;
use tokio::sync::{broadcast, mpsc};
use tokio::time::Sleep;
use uuid::Uuid;

use crate::builder::EngineOptions;
use crate::pipeline::{
    convert_dictionary_entries, normalized_app_name, polish_status_db_str, tone_for_category,
};
use crate::{EngineCommand, EngineHandle, EngineStatus};

struct ActiveCapture {
    mode: DictationMode,
    hands_free: bool,
    context: AppContext,
    textbox: TextBoxInfo,
    target_window_id: Option<u64>,
    stream: Option<Box<dyn AudioCaptureStream>>,
    frame_rx: mpsc::Receiver<AudioFrame>,
    samples: Vec<f32>,
    sample_rate: u32,
    vad: Box<dyn Vad>,
    vad_framer: VadFramer,
    saw_speech: bool,
    silence_ms: u64,
    speech_ms: u64,
    last_level_emit: Instant,
    streaming: Option<Box<dyn StreamingSession>>,
    partial_rx: Option<mpsc::Receiver<String>>,
    hotwords: Vec<String>,
    all_dict_entries: Vec<StoreDictionaryEntry>,
}

struct ArmingState {
    mode: DictationMode,
    hands_free: bool,
    context: AppContext,
    textbox: TextBoxInfo,
    target_window_id: Option<u64>,
    deadline: std::pin::Pin<Box<Sleep>>,
}

struct UndoPolishEntry {
    polish_id: String,
    original_text: String,
    target_app_name: String,
    target_window_id: Option<u64>,
}

struct ActiveMeeting {
    recorder: ChunkedRecorder,
    mic_stream: Option<Box<dyn AudioCaptureStream>>,
    mic_rx: Option<mpsc::Receiver<AudioFrame>>,
    saw_mic_frames: bool,
    loop_stream: Option<Box<dyn AudioCaptureStream>>,
    loop_rx: Option<mpsc::Receiver<AudioFrame>>,
    saw_loop_frames: bool,
}

struct PendingEditCheck {
    inserted_text: String,
    original_before_caret: String,
    app_name: String,
    deadline: std::pin::Pin<Box<Sleep>>,
}

/// Check whether the active or fallback ASR backend is currently installed/available
/// without borrowing `&AgamEngine` across `.await`.
async fn check_any_asr_available(asr_registry: Arc<BackendRegistry>, fallback_id: String) -> bool {
    if asr_registry.active().is_available().await {
        return true;
    }
    if let Some(fb) = asr_registry.fallback()
        && fb.is_available().await
    {
        return true;
    }
    let cfg_fb = BackendId::from(fallback_id.as_str());
    if let Some(fb) = asr_registry.get(&cfg_fb)
        && fb.is_available().await
    {
        return true;
    }
    false
}

/// Execute optional LLM refinement with ±40% length guardrail without borrowing `&AgamEngine`,
/// keeping `tokio::select!` futures `Send` when raced against `wait_for_cancel()`.
async fn run_refine_with_guardrail(
    llm_registry: Arc<RefinerRegistry>,
    timeout_ms: u64,
    cleaned_text: String,
    context: AppContext,
    language: Option<String>,
    dictionary_hints: Vec<String>,
    text_before_caret: Option<String>,
) -> (String, String, u64) {
    let refiner = llm_registry.active();
    let refiner_id = refiner.id().to_string();
    if refiner_id == "off" || cleaned_text.trim().is_empty() {
        return (cleaned_text, refiner_id, 0);
    }

    let category = context.category;
    let req = RefineRequest {
        raw_text: cleaned_text.clone(),
        language,
        tone: tone_for_category(category),
        app_context: context,
        category,
        dictionary_hints,
        text_before_caret,
        timeout_ms,
    };

    let started = Instant::now();
    let timeout = Duration::from_millis(timeout_ms.max(1));
    let result = tokio::time::timeout(timeout, refiner.refine(&req)).await;
    let lat_ms = started.elapsed().as_millis() as u64;

    match result {
        Ok(Ok(resp)) => {
            let candidate = strip_thinking_tags(&resp.text);
            if within_length_guardrail(&cleaned_text, &candidate, MAX_LENGTH_DEVIATION_RATIO) {
                (candidate, resp.engine, lat_ms)
            } else {
                tracing::warn!(
                    engine = %resp.engine,
                    "LLM refine output failed ±40% length guardrail; falling back to cleaned text"
                );
                (cleaned_text, "rules".to_string(), lat_ms)
            }
        }
        Ok(Err(e)) => {
            tracing::warn!(engine = %refiner_id, error = %e, "LLM refine failed; falling back to cleaned text");
            (cleaned_text, "rules".to_string(), lat_ms)
        }
        Err(_) => {
            tracing::warn!(engine = %refiner_id, timeout_ms, "LLM refine timed out; falling back to cleaned text");
            (cleaned_text, "rules".to_string(), lat_ms)
        }
    }
}

/// Run wrong-window focus check and Win32/OS text insertion off the Tokio worker thread.
async fn insert_with_focus_guard(
    platform: Arc<dyn Platform>,
    text: String,
    strategy: InsertStrategy,
    target_app_name: String,
    target_window_id: Option<u64>,
) -> PasteOutcome {
    match tokio::task::spawn_blocking(move || {
        if strategy != InsertStrategy::ClipboardOnly {
            let current_window_id = platform.context().active_window_id();
            if target_window_id.is_some() && current_window_id != target_window_id {
                let _ = platform
                    .inserter()
                    .insert(&text, InsertStrategy::ClipboardOnly);
                return PasteOutcome::ClipboardOnly {
                    reason: "active window changed before paste".into(),
                };
            }
            if target_window_id.is_none()
                && !target_app_name.is_empty()
                && let Ok(cur_ctx) = platform.context().active_context()
                && !cur_ctx.app_name.is_empty()
                && !cur_ctx.app_name.eq_ignore_ascii_case(&target_app_name)
            {
                let _ = platform
                    .inserter()
                    .insert(&text, InsertStrategy::ClipboardOnly);
                return PasteOutcome::ClipboardOnly {
                    reason: format!(
                        "active app changed ({target_app_name} -> {}) before paste",
                        cur_ctx.app_name
                    ),
                };
            }
        }

        match platform
            .inserter()
            .insert_for_window(&text, strategy, target_window_id)
        {
            Ok(o) => o,
            Err(e) => PasteOutcome::Failed(e.to_string()),
        }
    })
    .await
    {
        Ok(outcome) => outcome,
        Err(e) => PasteOutcome::Failed(format!("inserter worker panicked: {e}")),
    }
}

/// Core Tokio actor orchestrating Agam's dictation, polish, command, scratchpad,
/// hot-swap, maintenance, and meeting workflows.
pub struct AgamEngine {
    config: Config,
    platform: Arc<dyn Platform>,
    store: Store,
    asr_registry: Arc<BackendRegistry>,
    llm_registry: Arc<RefinerRegistry>,
    audio_capture: Arc<dyn AudioCapture>,
    loopback_capture: Arc<dyn LoopbackCapture>,
    vad_factory: Arc<dyn Fn() -> Box<dyn Vad> + Send + Sync>,
    text_processor: Arc<dyn TextProcessor>,
    options: EngineOptions,

    state: DictationState,
    mode: DictationMode,
    paused: bool,
    asr_available: bool,
    /// Monotonic generation counter incremented on capture start, cancel, and shutdown
    /// so stale async completions can never mutate state or insert delayed text.
    request_seq: u64,
    last_dictated_text: Option<String>,
    last_dictated_app_name: String,
    last_dictated_window_id: Option<u64>,
    undo_polish: Option<UndoPolishEntry>,
    active_scratchpad_note_id: Option<String>,

    arming: Option<ArmingState>,
    capture: Option<ActiveCapture>,
    active_meeting: Option<ActiveMeeting>,
    meeting_detector: MeetingDetector,
    pending_edit_checks: Vec<PendingEditCheck>,

    cmd_tx: mpsc::Sender<EngineCommand>,
    cmd_rx: mpsc::Receiver<EngineCommand>,
    event_tx: broadcast::Sender<AgamEvent>,
    hotkey_rx: mpsc::Receiver<HotkeyEvent>,
}

/// Spawn an [`AgamEngine`] actor on the current Tokio runtime and return its handle and join handle.
pub fn spawn_engine_actor(engine: AgamEngine) -> (EngineHandle, tokio::task::JoinHandle<()>) {
    let handle = engine.handle();
    let task = tokio::spawn(engine.run());
    (handle, task)
}

impl AgamEngine {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        config: Config,
        platform: Arc<dyn Platform>,
        store: Store,
        asr_registry: Arc<BackendRegistry>,
        llm_registry: Arc<RefinerRegistry>,
        audio_capture: Arc<dyn AudioCapture>,
        loopback_capture: Arc<dyn LoopbackCapture>,
        vad_factory: Arc<dyn Fn() -> Box<dyn Vad> + Send + Sync>,
        text_processor: Arc<dyn TextProcessor>,
        options: EngineOptions,
    ) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel(options.command_channel_capacity.max(16));
        let (event_tx, _) = broadcast::channel(options.event_channel_capacity.max(32));
        let hotkey_rx = platform.hotkeys().subscribe();
        let meeting_detector = MeetingDetector::new(options.meeting_cooldown, true);

        Self {
            config,
            platform,
            store,
            asr_registry,
            llm_registry,
            audio_capture,
            loopback_capture,
            vad_factory,
            text_processor,
            options,
            state: DictationState::Idle,
            mode: DictationMode::Dictation,
            paused: false,
            asr_available: false,
            request_seq: 0,
            last_dictated_text: None,
            last_dictated_app_name: String::new(),
            last_dictated_window_id: None,
            undo_polish: None,
            active_scratchpad_note_id: None,
            arming: None,
            capture: None,
            active_meeting: None,
            meeting_detector,
            pending_edit_checks: Vec::new(),
            cmd_tx,
            cmd_rx,
            event_tx,
            hotkey_rx,
        }
    }

    /// Return a cloneable [`EngineHandle`] connected to this engine instance.
    pub fn handle(&self) -> EngineHandle {
        EngineHandle::new(self.cmd_tx.clone(), self.event_tx.clone())
    }

    /// Run the engine actor loop until [`EngineCommand::Shutdown`] or all senders drop.
    pub async fn run(mut self) {
        // Reconcile configured ASR backend against actually installed models on startup
        // (e.g. legacy "sherpa-parakeet" config auto-falls back to installed local Whisper).
        self.reconcile_asr_backend().await;

        // Register OS global hotkeys so push-to-talk / hands-free / polish / cancel fire live.
        self.register_hotkeys();

        // Recover any meeting recordings left in Recording/Paused state after a crash/restart.
        self.recover_interrupted_meetings().await;

        let mut maintenance_tick = tokio::time::interval(
            self.options
                .maintenance_interval
                .max(Duration::from_secs(1)),
        );
        maintenance_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Consume the immediate first tick so we don't prune/unload at startup.
        maintenance_tick.tick().await;

        let mut meeting_tick = tokio::time::interval(
            self.options
                .meeting_poll_interval
                .max(Duration::from_secs(1)),
        );
        meeting_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        meeting_tick.tick().await;

        loop {
            let arming_fut = async {
                if let Some(arm) = &mut self.arming {
                    arm.deadline.as_mut().await;
                } else {
                    std::future::pending::<()>().await;
                }
            };

            let (cap_frame_rx, cap_partial_rx) = match &mut self.capture {
                Some(cap) => (Some(&mut cap.frame_rx), cap.partial_rx.as_mut()),
                None => (None, None),
            };
            let frame_fut = async {
                if let Some(rx) = cap_frame_rx {
                    rx.recv().await
                } else {
                    std::future::pending::<Option<AudioFrame>>().await
                }
            };
            let partial_fut = async {
                if let Some(rx) = cap_partial_rx {
                    rx.recv().await
                } else {
                    std::future::pending::<Option<String>>().await
                }
            };

            let (mtg_mic_rx, mtg_loop_rx) = match &mut self.active_meeting {
                Some(mtg) => (mtg.mic_rx.as_mut(), mtg.loop_rx.as_mut()),
                None => (None, None),
            };
            let meeting_mic_fut = async {
                if let Some(rx) = mtg_mic_rx {
                    rx.recv().await
                } else {
                    std::future::pending::<Option<AudioFrame>>().await
                }
            };
            let meeting_loop_fut = async {
                if let Some(rx) = mtg_loop_rx {
                    rx.recv().await
                } else {
                    std::future::pending::<Option<AudioFrame>>().await
                }
            };

            let edit_check_fut = async {
                if let Some(first) = self.pending_edit_checks.first_mut() {
                    first.deadline.as_mut().await;
                } else {
                    std::future::pending::<()>().await;
                }
            };

            tokio::select! {
                cmd = self.cmd_rx.recv() => {
                    match cmd {
                        Some(EngineCommand::Shutdown) | None => {
                            self.cancel_active_capture();
                            if self.active_meeting.is_some() {
                                self.stop_meeting().await;
                            }
                            break;
                        }
                        Some(c) => self.handle_command(c).await,
                    }
                }
                hk = self.hotkey_rx.recv() => {
                    if let Some(event) = hk {
                        self.handle_hotkey(event).await;
                    }
                }
                _ = arming_fut => {
                    self.complete_arming().await;
                }
                maybe_frame = frame_fut => {
                    if let Some(frame) = maybe_frame {
                        let should_stop = self.handle_audio_frame(frame).await;
                        if should_stop {
                            self.finalize_capture().await;
                        }
                    } else if self.capture.is_some() {
                        // Frame channel closed unexpectedly (e.g., mic unplugged or test dropped sender).
                        self.finalize_capture().await;
                    }
                }
                maybe_partial = partial_fut => {
                    if let Some(text) = maybe_partial {
                        self.emit(AgamEvent::Partial(text));
                    } else if let Some(cap) = &mut self.capture {
                        cap.partial_rx = None;
                    }
                }
                maybe_mtg_mic = meeting_mic_fut => {
                    if let Some(frame) = maybe_mtg_mic {
                        if let Some(mtg) = &mut self.active_meeting {
                            mtg.saw_mic_frames = true;
                            if let Err(e) = mtg.recorder.push_samples(AudioChannel::Mic, &frame.samples) {
                                tracing::warn!(error = %e, "meeting mic chunk push failed");
                            }
                        }
                    } else if let Some(mtg) = &mut self.active_meeting {
                        mtg.mic_rx = None;
                    }
                }
                maybe_mtg_loop = meeting_loop_fut => {
                    if let Some(frame) = maybe_mtg_loop {
                        if let Some(mtg) = &mut self.active_meeting {
                            mtg.saw_loop_frames = true;
                            if let Err(e) = mtg.recorder.push_samples(AudioChannel::Loopback, &frame.samples) {
                                tracing::warn!(error = %e, "meeting loopback chunk push failed");
                            }
                        }
                    } else if let Some(mtg) = &mut self.active_meeting {
                        mtg.loop_rx = None;
                    }
                }
                _ = edit_check_fut => {
                    if !self.pending_edit_checks.is_empty() {
                        let check = self.pending_edit_checks.remove(0);
                        self.run_edit_detection(check).await;
                    }
                }
                _ = maintenance_tick.tick() => {
                    self.run_maintenance().await;
                }
                _ = meeting_tick.tick() => {
                    self.poll_meetings();
                }
            }
        }
    }

    fn emit(&self, event: AgamEvent) {
        let _ = self.event_tx.send(event);
    }

    fn next_request_seq(&mut self) -> u64 {
        self.request_seq = self.request_seq.wrapping_add(1);
        self.request_seq
    }

    async fn recover_interrupted_meetings(&mut self) {
        let dir = self.options.meetings_dir.clone();
        if !dir.is_dir() {
            return;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return;
        };
        let mut session_dirs: Vec<std::path::PathBuf> = entries
            .filter_map(|e| e.ok().map(|entry| entry.path()))
            .filter(|p| p.is_dir() && p.join("manifest.json").is_file())
            .collect();
        session_dirs.sort();

        for session_dir in session_dirs {
            let Ok(manifest) = ChunkedRecorder::peek_manifest(&session_dir) else {
                tracing::warn!(path = %session_dir.display(), "skipping unreadable meeting manifest");
                continue;
            };
            if !matches!(
                manifest.state,
                MeetingState::Recording | MeetingState::Paused
            ) {
                continue;
            }

            let Ok((mut recorder, report)) = ChunkedRecorder::recover_with_report(&session_dir)
            else {
                tracing::warn!(path = %session_dir.display(), "failed to recover interrupted meeting");
                continue;
            };
            let rec_manifest = recorder.manifest().clone();
            let chunk_count = rec_manifest.chunks.len();
            let ended_at = now_ms();
            let target_state = if chunk_count > 0 {
                MeetingState::Completed
            } else {
                MeetingState::Failed
            };

            let mut summary = format!(
                "Recovered interrupted meeting session ({chunk_count} chunk(s) preserved)."
            );
            if !report.adopted_orphans.is_empty() {
                summary.push_str(&format!(
                    "\n\nAdopted orphaned chunks: {}.",
                    report.adopted_orphans.join(", ")
                ));
            }
            if !report.skipped_unreadable.is_empty() {
                summary.push_str(&format!(
                    "\n\nSkipped unreadable chunks: {}.",
                    report.skipped_unreadable.join(", ")
                ));
            }

            let record = MeetingRecord {
                id: rec_manifest.meeting_id.clone(),
                title: rec_manifest.title.clone(),
                started_at: rec_manifest.started_at_ms,
                ended_at: Some(ended_at),
                audio_path: Some(session_dir.display().to_string()),
                summary_md: Some(summary),
                language: None,
            };
            if let Err(e) = self.store.create_meeting(record).await {
                tracing::warn!(
                    meeting_id = %rec_manifest.meeting_id,
                    error = %e,
                    "failed to persist recovered meeting record"
                );
            }
            if let Err(e) = recorder.mark_recovered(ended_at, target_state) {
                tracing::warn!(
                    meeting_id = %rec_manifest.meeting_id,
                    error = %e,
                    "failed to update recovered meeting manifest state"
                );
            } else {
                tracing::info!(
                    meeting_id = %rec_manifest.meeting_id,
                    chunks = chunk_count,
                    orphans = report.adopted_orphans.len(),
                    skipped = report.skipped_unreadable.len(),
                    "recovered interrupted meeting session"
                );
            }
        }
    }

    fn register_hotkeys(&self) {
        self.platform
            .hotkeys()
            .set_hold_threshold_ms(self.config.hotkeys.hold_threshold_ms);
        let bindings = build_hotkey_bindings(&self.config.hotkeys);
        match self.platform.hotkeys().register(&bindings) {
            Ok(()) => {
                tracing::info!(
                    count = bindings.len(),
                    ptt = %self.config.hotkeys.push_to_talk,
                    "registered global hotkeys"
                );
            }
            Err(e) => {
                tracing::warn!(error = %e, "failed to register global hotkeys");
                self.emit(AgamEvent::Error {
                    stage: "hotkeys".into(),
                    message: format!("failed to register global hotkeys: {e}"),
                });
            }
        }
    }

    fn set_state(&mut self, next: DictationState) {
        self.platform.hotkeys().set_cancel_active(next.is_active());
        self.state = next.clone();
        self.emit(AgamEvent::StateChanged {
            state: next,
            mode: self.mode,
        });
    }

    async fn settle_to_idle(&mut self) {
        if !self.options.transient_state_hold.is_zero() {
            tokio::time::sleep(self.options.transient_state_hold).await;
        }
        self.set_state(DictationState::Idle);
    }

    async fn reconcile_asr_backend(&mut self) {
        let active = self.asr_registry.active();
        if active.is_available().await {
            self.asr_available = true;
            return;
        }

        // Configured default is unavailable: prefer centralized recommendation, configured
        // fallback, any available TinyASR pack, then remaining installed backends.
        let active_id = active.id();
        let recommended = BackendId::from(agam_models::recommended_asr_model_id());
        let configured_fb = BackendId::from(self.config.asr.fallback.as_str());
        let mut ordered: Vec<BackendId> = Vec::new();
        for prio in [recommended, configured_fb] {
            if prio != active_id && !ordered.contains(&prio) {
                ordered.push(prio);
            }
        }
        let all_ids = self.asr_registry.list_ids();
        for id in &all_ids {
            if *id != active_id && id.as_str().starts_with("tinyasr-") && !ordered.contains(id) {
                ordered.push(id.clone());
            }
        }
        for id in all_ids {
            if id != active_id && !ordered.contains(&id) {
                ordered.push(id);
            }
        }

        let mut fallback_pick: Option<BackendId> = None;
        for cand_id in ordered {
            if let Some(engine) = self.asr_registry.get(&cand_id)
                && engine.is_available().await
            {
                fallback_pick = Some(cand_id);
                break;
            }
        }

        if let Some(next_id) = fallback_pick
            && self.asr_registry.set_active(&next_id).is_ok()
        {
            tracing::warn!(
                configured = %active_id,
                selected = %next_id,
                "configured ASR backend unavailable; auto-switched to installed backend"
            );
            self.config.asr.default = next_id.to_string();
            self.asr_available = true;
            self.emit(AgamEvent::BackendSwitched {
                kind: BackendKind::Asr,
                id: next_id.to_string(),
            });
            return;
        }

        self.asr_available = check_any_asr_available(
            Arc::clone(&self.asr_registry),
            self.config.asr.fallback.clone(),
        )
        .await;
    }

    fn status_snapshot(&self) -> EngineStatus {
        let active = self.asr_registry.active();
        let active_asr = active.id().to_string();
        let active_asr_streaming = active.capabilities().streaming;
        let active_llm = self.llm_registry.active_id();
        EngineStatus {
            state: self.state.clone(),
            mode: self.mode,
            active_asr,
            active_llm,
            recording_meeting: self.active_meeting.is_some(),
            asr_available: self.asr_available,
            active_asr_streaming,
        }
    }

    async fn handle_command(&mut self, cmd: EngineCommand) {
        match cmd {
            EngineCommand::StartCapture { mode } => {
                if self.paused {
                    tracing::debug!("ignoring StartCapture while engine is paused");
                    return;
                }
                self.begin_capture(mode, false, Duration::ZERO).await;
            }
            EngineCommand::StopCapture => {
                if self.arming.is_some() {
                    self.cancel_active_capture();
                    self.set_state(DictationState::Cancelled);
                    self.settle_to_idle().await;
                } else if self.capture.is_some() {
                    self.finalize_capture().await;
                }
            }
            EngineCommand::Cancel => {
                if self.arming.is_some() || self.capture.is_some() || self.state.is_active() {
                    self.cancel_active_capture();
                    self.set_state(DictationState::Cancelled);
                    self.settle_to_idle().await;
                }
            }
            EngineCommand::ToggleHandsFree => {
                if self.paused {
                    return;
                }
                if self.capture.is_some() {
                    self.finalize_capture().await;
                } else if self.arming.is_some() {
                    self.complete_arming().await;
                    if let Some(cap) = &mut self.capture {
                        cap.hands_free = true;
                    }
                } else {
                    self.begin_capture(DictationMode::Dictation, true, Duration::ZERO)
                        .await;
                }
            }
            EngineCommand::ReloadConfig(new_cfg) => {
                if let Err(e) = new_cfg.validate() {
                    self.emit(AgamEvent::Error {
                        stage: "config".into(),
                        message: format!("invalid config rejected: {e}"),
                    });
                    return;
                }
                let hotkeys_changed = self.config.hotkeys != new_cfg.hotkeys;
                self.config = *new_cfg;
                if hotkeys_changed {
                    self.register_hotkeys();
                }
                if self
                    .asr_registry
                    .set_active(&BackendId::from(self.config.asr.default.as_str()))
                    .is_ok()
                {
                    self.emit(AgamEvent::BackendSwitched {
                        kind: BackendKind::Asr,
                        id: self.config.asr.default.clone(),
                    });
                }
                let _ = self
                    .asr_registry
                    .set_fallback(&BackendId::from(self.config.asr.fallback.as_str()));
                self.reconcile_asr_backend().await;
                if self.llm_registry.switch(&self.config.llm.default).is_ok() {
                    self.emit(AgamEvent::BackendSwitched {
                        kind: BackendKind::Llm,
                        id: self.config.llm.default.clone(),
                    });
                }
            }
            EngineCommand::SwitchAsrBackend { id } => {
                let backend_id = BackendId::from(id.as_str());
                match self.asr_registry.set_active(&backend_id) {
                    Ok(()) => {
                        self.config.asr.default = id.clone();
                        self.asr_available = check_any_asr_available(
                            Arc::clone(&self.asr_registry),
                            self.config.asr.fallback.clone(),
                        )
                        .await;
                        self.emit(AgamEvent::BackendSwitched {
                            kind: BackendKind::Asr,
                            id,
                        });
                    }
                    Err(e) => {
                        self.emit(AgamEvent::Error {
                            stage: "switch_asr".into(),
                            message: e.to_string(),
                        });
                    }
                }
            }
            EngineCommand::SwitchLlmBackend { id } => match self.llm_registry.switch(&id) {
                Ok(_) => {
                    self.config.llm.default = id.clone();
                    self.emit(AgamEvent::BackendSwitched {
                        kind: BackendKind::Llm,
                        id,
                    });
                }
                Err(e) => {
                    self.emit(AgamEvent::Error {
                        stage: "switch_llm".into(),
                        message: e.to_string(),
                    });
                }
            },
            EngineCommand::PasteLast => {
                if let Some(text) = self.last_dictated_text.clone() {
                    let outcome = insert_with_focus_guard(
                        Arc::clone(&self.platform),
                        text,
                        InsertStrategy::Auto,
                        self.last_dictated_app_name.clone(),
                        self.last_dictated_window_id,
                    )
                    .await;
                    self.emit(AgamEvent::Inserted { outcome });
                } else {
                    self.emit(AgamEvent::Error {
                        stage: "paste_last".into(),
                        message: "no dictated text available to paste".into(),
                    });
                }
            }
            EngineCommand::UndoPolish => {
                if let Some(entry) = self.undo_polish.take() {
                    let outcome = insert_with_focus_guard(
                        Arc::clone(&self.platform),
                        entry.original_text.clone(),
                        InsertStrategy::Auto,
                        entry.target_app_name.clone(),
                        entry.target_window_id,
                    )
                    .await;
                    match outcome {
                        PasteOutcome::Pasted | PasteOutcome::Typed => {
                            if let Err(e) =
                                self.store.mark_polish_undone(&entry.polish_id, true).await
                            {
                                tracing::warn!(error = %e, "failed to mark polish undone in store");
                            }
                            self.emit(AgamEvent::Inserted { outcome });
                        }
                        PasteOutcome::ClipboardOnly { .. } => {
                            self.emit(AgamEvent::Inserted { outcome });
                        }
                        PasteOutcome::Failed(ref err) => {
                            let msg = err.clone();
                            // Restore undo entry so caller can retry.
                            self.undo_polish = Some(entry);
                            self.emit(AgamEvent::Error {
                                stage: "undo_polish".into(),
                                message: msg,
                            });
                        }
                    }
                } else {
                    self.emit(AgamEvent::Error {
                        stage: "undo_polish".into(),
                        message: "no recent polish operation to undo".into(),
                    });
                }
            }
            EngineCommand::SetPaused(paused) => {
                self.paused = paused;
                if paused && (self.arming.is_some() || self.capture.is_some()) {
                    self.cancel_active_capture();
                    self.set_state(DictationState::Cancelled);
                    self.settle_to_idle().await;
                }
            }
            EngineCommand::StartMeeting { title } => {
                self.start_meeting(title).await;
            }
            EngineCommand::StopMeeting => {
                self.stop_meeting().await;
            }
            EngineCommand::GetStatus(reply) => {
                self.asr_available = check_any_asr_available(
                    Arc::clone(&self.asr_registry),
                    self.config.asr.fallback.clone(),
                )
                .await;
                let _ = reply.send(self.status_snapshot());
            }
            EngineCommand::RefreshModels => {
                self.reconcile_asr_backend().await;
            }
            EngineCommand::RerunHistory { id, asr_id, llm_id } => {
                self.rerun_history(id, asr_id, llm_id).await;
            }
            EngineCommand::Shutdown => {}
        }
    }

    async fn handle_hotkey(&mut self, event: HotkeyEvent) {
        if self.paused && !matches!(event, HotkeyEvent::Pressed(HotkeyKind::Cancel)) {
            return;
        }
        match event {
            HotkeyEvent::Pressed(HotkeyKind::PushToTalk) => {
                if self.arming.is_none() && self.capture.is_none() && !self.state.is_active() {
                    // Avoid double hold-threshold latency when the platform hook already waited.
                    let hold = if self.platform.hotkeys().hold_already_enforced() {
                        Duration::ZERO
                    } else {
                        Duration::from_millis(self.config.hotkeys.hold_threshold_ms)
                    };
                    self.begin_capture(DictationMode::Dictation, false, hold)
                        .await;
                }
            }
            HotkeyEvent::Released(HotkeyKind::PushToTalk) => {
                if self.arming.is_some() && self.mode == DictationMode::Dictation {
                    self.cancel_active_capture();
                    self.set_state(DictationState::Cancelled);
                    self.settle_to_idle().await;
                } else if let Some(cap) = &self.capture
                    && cap.mode == DictationMode::Dictation
                    && !cap.hands_free
                {
                    self.finalize_capture().await;
                }
            }
            HotkeyEvent::DoubleTapped(HotkeyKind::PushToTalk)
            | HotkeyEvent::Pressed(HotkeyKind::HandsFree)
            | HotkeyEvent::DoubleTapped(HotkeyKind::HandsFree) => {
                if self.capture.is_some() {
                    self.finalize_capture().await;
                } else if self.arming.is_some() {
                    self.complete_arming().await;
                    if let Some(cap) = &mut self.capture {
                        cap.hands_free = true;
                    }
                } else {
                    self.begin_capture(DictationMode::Dictation, true, Duration::ZERO)
                        .await;
                }
            }
            HotkeyEvent::Pressed(HotkeyKind::Polish) => {
                if self.arming.is_none() && self.capture.is_none() && !self.state.is_active() {
                    self.begin_capture(DictationMode::Polish, false, Duration::ZERO)
                        .await;
                } else if let Some(cap) = &self.capture
                    && cap.mode == DictationMode::Polish
                {
                    self.finalize_capture().await;
                }
            }
            HotkeyEvent::Released(HotkeyKind::Polish) => {
                if let Some(cap) = &self.capture
                    && cap.mode == DictationMode::Polish
                    && !cap.hands_free
                {
                    self.finalize_capture().await;
                }
            }
            HotkeyEvent::Pressed(HotkeyKind::Scratchpad) => {
                if self.arming.is_none() && self.capture.is_none() && !self.state.is_active() {
                    self.begin_capture(DictationMode::Scratchpad, true, Duration::ZERO)
                        .await;
                } else if let Some(cap) = &self.capture
                    && cap.mode == DictationMode::Scratchpad
                {
                    self.finalize_capture().await;
                }
            }
            HotkeyEvent::Pressed(HotkeyKind::Cancel)
                if self.arming.is_some() || self.capture.is_some() || self.state.is_active() =>
            {
                self.cancel_active_capture();
                self.set_state(DictationState::Cancelled);
                self.settle_to_idle().await;
            }
            _ => {}
        }
    }

    async fn begin_capture(&mut self, mode: DictationMode, hands_free: bool, arm_delay: Duration) {
        if self.capture.is_some() || self.arming.is_some() {
            return;
        }
        self.next_request_seq();

        // Refuse to open the mic or enter Listening when no ASR backend is installed/available.
        let asr_ready = check_any_asr_available(
            Arc::clone(&self.asr_registry),
            self.config.asr.fallback.clone(),
        )
        .await;
        self.asr_available = asr_ready;
        if !asr_ready {
            self.emit(AgamEvent::Error {
                stage: "asr_unavailable".into(),
                message: "No local speech model installed. Download a speech model in Settings -> Models to start dictating.".into(),
            });
            self.set_state(DictationState::Idle);
            return;
        }

        // Capture focused app context, window handle, and textbox snapshot once BEFORE any focus shifts.
        let target_window_id = self.platform.context().active_window_id();
        let textbox = self
            .platform
            .context()
            .focused_textbox()
            .unwrap_or_default();
        let context = if !textbox.app_context.app_name.is_empty() {
            textbox.app_context.clone()
        } else {
            self.platform
                .context()
                .active_context()
                .unwrap_or_else(|_| textbox.app_context.clone())
        };

        self.mode = mode;

        // Validate Polish preconditions early so we never record useless audio.
        if mode == DictationMode::Polish {
            if !textbox.is_editable {
                self.record_polish_early_error(&context, "", PolishStatus::NotEditable)
                    .await;
                self.emit(AgamEvent::Error {
                    stage: "polish".into(),
                    message: "focused text box is not editable".into(),
                });
                self.set_state(DictationState::Error("target is not editable".into()));
                self.settle_to_idle().await;
                return;
            }
            let selected = textbox.selected_text.as_deref().unwrap_or("").trim();
            if selected.is_empty() {
                self.record_polish_early_error(&context, "", PolishStatus::NoText)
                    .await;
                self.emit(AgamEvent::Error {
                    stage: "polish".into(),
                    message: "no text selected for polish mode".into(),
                });
                self.set_state(DictationState::Error("no text selected".into()));
                self.settle_to_idle().await;
                return;
            }
        }

        self.set_state(DictationState::Arming);
        self.arming = Some(ArmingState {
            mode,
            hands_free,
            context,
            textbox,
            target_window_id,
            deadline: Box::pin(tokio::time::sleep(arm_delay)),
        });

        if arm_delay.is_zero() {
            self.complete_arming().await;
        }
    }

    async fn complete_arming(&mut self) {
        let Some(arm) = self.arming.take() else {
            return;
        };

        let sample_rate = self.config.audio.sample_rate;
        let pre_roll_ms = self.config.audio.pre_roll_ms;
        let (frame_tx, frame_rx) = mpsc::channel(256);

        let stream = match self.audio_capture.start(
            self.config.audio.device.as_deref(),
            sample_rate,
            pre_roll_ms,
            frame_tx,
        ) {
            Ok(s) => s,
            Err(e) => {
                let msg = format!("audio capture failed: {e}");
                self.emit(AgamEvent::Error {
                    stage: "audio_capture".into(),
                    message: msg.clone(),
                });
                self.set_state(DictationState::Error(msg));
                self.settle_to_idle().await;
                return;
            }
        };

        // Pre-fetch dictionary once per capture so streaming partials receive hotwords too.
        let all_dict_entries = self.store.list_dictionary(false).await.unwrap_or_default();
        let (_, _, hotwords) = convert_dictionary_entries(&all_dict_entries);

        // Optionally start streaming ASR session for live partial transcripts + second-pass finish.
        let (streaming, partial_rx) = if self.config.asr.streaming_partials {
            self.maybe_start_stream(&arm.context, &hotwords).await
        } else {
            (None, None)
        };

        self.capture = Some(ActiveCapture {
            mode: arm.mode,
            hands_free: arm.hands_free,
            context: arm.context,
            textbox: arm.textbox,
            target_window_id: arm.target_window_id,
            stream: Some(stream),
            frame_rx,
            samples: Vec::new(),
            sample_rate,
            vad: (self.vad_factory)(),
            vad_framer: VadFramer::for_ms(sample_rate, 20),
            saw_speech: false,
            silence_ms: 0,
            speech_ms: 0,
            last_level_emit: Instant::now() - self.options.level_emit_interval,
            streaming,
            partial_rx,
            hotwords,
            all_dict_entries,
        });

        self.set_state(DictationState::Recording);
    }

    async fn maybe_start_stream(
        &mut self,
        context: &AppContext,
        hotwords: &[String],
    ) -> (
        Option<Box<dyn StreamingSession>>,
        Option<mpsc::Receiver<String>>,
    ) {
        let engine = self
            .asr_registry
            .resolve_for_stream(
                &self.config.asr,
                Some(&context.app_name),
                self.config.asr.language.as_deref(),
            )
            .await;
        if !engine.capabilities().streaming || !engine.is_available().await {
            return (None, None);
        }
        let (partial_tx, partial_rx) = mpsc::channel(32);
        let opts = AsrOptions {
            language: self.config.asr.language.clone(),
            hotwords: hotwords.to_vec(),
            ..Default::default()
        };
        match engine.start_stream(&opts, partial_tx).await {
            Ok(session) => (Some(session), Some(partial_rx)),
            Err(e) => {
                tracing::debug!(error = %e, "streaming ASR unavailable; falling back to batch");
                (None, None)
            }
        }
    }

    async fn handle_audio_frame(&mut self, frame: AudioFrame) -> bool {
        let Some(cap) = &mut self.capture else {
            return false;
        };

        let sr = if frame.sample_rate > 0 {
            frame.sample_rate
        } else {
            cap.sample_rate
        };
        cap.sample_rate = sr;
        cap.samples.extend_from_slice(&frame.samples);

        // Emit throttled normalized audio level (~30 Hz). `frame.rms` from `RmsMeter` is already normalized to 0..=1.
        let now = Instant::now();
        if now.duration_since(cap.last_level_emit) >= self.options.level_emit_interval {
            let level = frame.rms.clamp(0.0, 1.0);
            let _ = self.event_tx.send(AgamEvent::AudioLevel(level));
            cap.last_level_emit = now;
        }

        // Feed streaming session if active.
        if let Some(session) = &mut cap.streaming
            && let Err(e) = session.push_audio(&frame.samples, sr).await
        {
            tracing::debug!(error = %e, "streaming session push failed");
            cap.streaming = None;
        }

        // Update VAD using fixed 20 ms windows and auto-stop on hands-free silence timeout.
        let mut should_stop = false;
        let vad_silence_ms = u64::from(self.config.audio.vad_silence_ms);
        let vad = &mut cap.vad;
        let saw_speech = &mut cap.saw_speech;
        let silence_ms = &mut cap.silence_ms;
        let speech_ms = &mut cap.speech_ms;
        let hands_free = cap.hands_free;
        cap.vad_framer.push(&frame.samples, |window| {
            let win_ms = ((window.len() as u64) * 1000) / u64::from(sr.max(1));
            if let Ok(decision) = vad.process(window, sr) {
                if decision.is_speech {
                    *saw_speech = true;
                    *silence_ms = 0;
                    *speech_ms = speech_ms.saturating_add(win_ms);
                } else if *saw_speech {
                    *silence_ms = silence_ms.saturating_add(win_ms);
                    if hands_free && *silence_ms >= vad_silence_ms {
                        should_stop = true;
                    }
                }
            }
        });

        should_stop
    }

    fn cancel_active_capture(&mut self) {
        self.next_request_seq();
        self.arming = None;
        if let Some(mut cap) = self.capture.take() {
            if let Some(mut stream) = cap.stream.take() {
                let _ = stream.stop();
            }
            if let Some(session) = cap.streaming.take() {
                session.cancel();
            }
        }
    }

    async fn finalize_capture(&mut self) {
        let Some(mut cap) = self.capture.take() else {
            return;
        };

        self.set_state(DictationState::Finalizing);

        // Drain any remaining queued audio frames before stopping (and forward tail audio to stream).
        let mut streaming = cap.streaming.take();
        while let Ok(frame) = cap.frame_rx.try_recv() {
            let sr = if frame.sample_rate > 0 {
                frame.sample_rate
            } else {
                cap.sample_rate
            };
            cap.sample_rate = sr;
            if let Some(session) = &mut streaming
                && let Err(e) = session.push_audio(&frame.samples, sr).await
            {
                tracing::debug!(error = %e, "tail streaming push failed");
                streaming = None;
            }
            cap.samples.extend_from_slice(&frame.samples);
        }

        let stream_samples = if let Some(mut stream) = cap.stream.take() {
            match stream.stop() {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!(error = %e, "error stopping audio capture stream");
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };

        // Release the duplicate frame buffer immediately once authoritative stream samples arrive.
        let samples = if !stream_samples.is_empty() {
            drop(cap.samples);
            stream_samples
        } else {
            cap.samples
        };
        let sample_rate = cap.sample_rate.max(1);
        let duration_ms = ((samples.len() as u64) * 1000) / u64::from(sample_rate);
        let total_started = Instant::now();

        // Reuse dictionary entries pre-fetched when capture started (avoids an extra SQLite read on stop).
        let (dict_entries, snippets, _) = convert_dictionary_entries(&cap.all_dict_entries);
        let hotwords = cap.hotwords;

        let req_seq = self.request_seq;
        // 1. Transcribe: finish active streaming session (full-context second pass) first,
        //    falling back to batch routing only if no stream succeeded.
        self.set_state(DictationState::Transcribing);
        let asr_started = Instant::now();
        let mut stream_transcript = None;
        if let Some(session) = streaming {
            let finish_fut = session.finish();
            tokio::select! {
                res = finish_fut => match res {
                    Ok(t) => stream_transcript = Some(t),
                    Err(e) => {
                        tracing::warn!(error = %e, "streaming finish failed; falling back to batch ASR");
                    }
                },
                cancelled = self.wait_for_cancel() => {
                    self.next_request_seq();
                    if cancelled {
                        self.set_state(DictationState::Cancelled);
                        self.settle_to_idle().await;
                    }
                    return;
                }
            }
        }

        let transcript = if let Some(t) = stream_transcript {
            t
        } else {
            let asr_opts = AsrOptions {
                language: self.config.asr.language.clone(),
                hotwords: hotwords.clone(),
                ..Default::default()
            };
            let asr_registry = Arc::clone(&self.asr_registry);
            let asr_cfg = self.config.asr.clone();
            let asr_app = cap.context.app_name.clone();
            let cancel_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let cancel_for_asr = Arc::clone(&cancel_flag);
            let transcribe_fut = asr_registry.transcribe_with_routing_cancellable(
                &asr_cfg,
                Some(&asr_app),
                &samples,
                sample_rate,
                &asr_opts,
                cancel_for_asr,
            );
            tokio::select! {
                res = transcribe_fut => match res {
                    Ok(t) => t,
                    Err(agam_core::AgamError::Cancelled) => {
                        self.set_state(DictationState::Cancelled);
                        self.settle_to_idle().await;
                        return;
                    }
                    Err(e) => {
                        let msg = format!("transcription failed: {e}");
                        self.emit(AgamEvent::Error {
                            stage: "asr".into(),
                            message: msg.clone(),
                        });
                        self.set_state(DictationState::Error(msg));
                        self.settle_to_idle().await;
                        return;
                    }
                },
                cancelled = self.wait_for_cancel() => {
                    cancel_flag.store(true, std::sync::atomic::Ordering::Release);
                    self.next_request_seq();
                    if cancelled {
                        self.set_state(DictationState::Cancelled);
                        self.settle_to_idle().await;
                        return;
                    }
                    return;
                }
            }
        };
        if self.request_seq != req_seq {
            return;
        }
        let lat_asr_ms = asr_started.elapsed().as_millis() as u64;
        let asr_engine = transcript.engine.to_string();
        let asr_text = transcript.text;

        // 2. Deterministic post-processing
        self.set_state(DictationState::PostProcessing);
        let processed = match self.text_processor.process(
            &asr_text,
            &cap.context,
            &dict_entries,
            &snippets,
            &[],
        ) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(error = %e, "text processor failed; using raw ASR text");
                agam_text::ProcessResult {
                    cleaned_text: asr_text.trim().to_string(),
                    matched_command: None,
                    applied_dictionary: Vec::new(),
                    applied_snippets: Vec::new(),
                    removed_fillers: 0,
                }
            }
        };
        let cleaned_text = processed.cleaned_text;

        // Update dictionary usage stats asynchronously.
        for phrase in &processed.applied_dictionary {
            let _ = self.store.increment_dictionary_used(phrase).await;
        }

        // Dispatch by mode.
        match cap.mode {
            DictationMode::Dictation => {
                self.complete_dictation(
                    cap.context,
                    cap.textbox,
                    cap.target_window_id,
                    samples,
                    sample_rate,
                    duration_ms,
                    cap.speech_ms,
                    asr_text,
                    cleaned_text,
                    transcript.language,
                    asr_engine,
                    hotwords,
                    lat_asr_ms,
                    total_started,
                )
                .await;
            }
            DictationMode::Scratchpad => {
                self.complete_scratchpad(
                    cap.context,
                    samples,
                    sample_rate,
                    duration_ms,
                    cap.speech_ms,
                    asr_text,
                    cleaned_text,
                    transcript.language,
                    asr_engine,
                    hotwords,
                    lat_asr_ms,
                    total_started,
                )
                .await;
            }
            DictationMode::Polish => {
                self.complete_polish(
                    cap.context,
                    cap.textbox,
                    cap.target_window_id,
                    cleaned_text,
                    total_started,
                )
                .await;
            }
            DictationMode::Command => {
                self.complete_command(
                    cap.context,
                    cap.target_window_id,
                    samples,
                    sample_rate,
                    duration_ms,
                    cap.speech_ms,
                    asr_text,
                    cleaned_text,
                    transcript.language,
                    asr_engine,
                    lat_asr_ms,
                    total_started,
                )
                .await;
            }
        }
    }

    async fn wait_for_cancel(&mut self) -> bool {
        loop {
            tokio::select! {
                cmd = self.cmd_rx.recv() => match cmd {
                    Some(EngineCommand::Cancel) => return true,
                    Some(EngineCommand::Shutdown) | None => return false,
                    Some(EngineCommand::GetStatus(reply)) => {
                        let _ = reply.send(self.status_snapshot());
                    }
                    Some(_) => {}
                },
                hk = self.hotkey_rx.recv() => match hk {
                    Some(HotkeyEvent::Pressed(HotkeyKind::Cancel)) => return true,
                    None => return std::future::pending::<bool>().await,
                    Some(_) => {}
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn complete_dictation(
        &mut self,
        context: AppContext,
        textbox: TextBoxInfo,
        target_window_id: Option<u64>,
        samples: Vec<f32>,
        sample_rate: u32,
        duration_ms: u64,
        speech_ms: u64,
        asr_text: String,
        cleaned_text: String,
        language: Option<String>,
        asr_engine: String,
        hotwords: Vec<String>,
        lat_asr_ms: u64,
        total_started: Instant,
    ) {
        let req_seq = self.request_seq;
        // 3. Optional LLM refine (cancellable via Escape / Cancel / Shutdown)
        self.set_state(DictationState::Refining);
        let refine_fut = run_refine_with_guardrail(
            Arc::clone(&self.llm_registry),
            self.config.llm.timeout_ms,
            cleaned_text.clone(),
            context.clone(),
            language.clone(),
            hotwords,
            textbox.text_before_caret.clone(),
        );
        let (final_text, llm_engine, lat_llm_ms) = tokio::select! {
            res = refine_fut => res,
            cancelled = self.wait_for_cancel() => {
                self.next_request_seq();
                if cancelled {
                    self.set_state(DictationState::Cancelled);
                    self.settle_to_idle().await;
                }
                return;
            }
        };
        if self.request_seq != req_seq {
            return;
        }

        // 4. Insert text (or ClipboardOnly fallback when target is not editable or focus shifted)
        self.set_state(DictationState::Inserting);
        self.last_dictated_text = Some(final_text.clone());
        self.last_dictated_app_name = context.app_name.clone();
        self.last_dictated_window_id = target_window_id;

        let outcome = if !textbox.is_editable {
            match insert_with_focus_guard(
                Arc::clone(&self.platform),
                final_text.clone(),
                InsertStrategy::ClipboardOnly,
                context.app_name.clone(),
                target_window_id,
            )
            .await
            {
                PasteOutcome::Pasted | PasteOutcome::Typed => PasteOutcome::ClipboardOnly {
                    reason: "target not editable".into(),
                },
                other => other,
            }
        } else {
            insert_with_focus_guard(
                Arc::clone(&self.platform),
                final_text.clone(),
                InsertStrategy::Auto,
                context.app_name.clone(),
                target_window_id,
            )
            .await
        };

        let lat_total_ms = total_started.elapsed().as_millis() as u64;
        let id = Uuid::now_v7().to_string();
        let status = match &outcome {
            PasteOutcome::Pasted => "pasted",
            PasteOutcome::Typed => "typed",
            PasteOutcome::ClipboardOnly { .. } => "clipboard_only",
            PasteOutcome::Failed(_) => "failed",
        };

        // 5. Persist history (+ optional encoded audio honoring retention policy)
        // Never persist empty/whitespace-only dictations into history.
        if self.config.retention.should_persist() && !final_text.trim().is_empty() {
            let audio_bytes = if !samples.is_empty() {
                tokio::task::spawn_blocking(move || {
                    agam_audio::encode_wav(&samples, sample_rate)
                        .ok()
                        .map(|enc| enc.bytes)
                })
                .await
                .unwrap_or(None)
            } else {
                None
            };
            let record = HistoryRecord {
                id: id.clone(),
                created_at: now_ms(),
                app: normalized_app_name(&context),
                window_title: context.window_title.clone(),
                url: context.url.clone(),
                language,
                asr_engine: asr_engine.clone(),
                llm_engine: llm_engine.clone(),
                asr_text: asr_text.clone(),
                cleaned_text: cleaned_text.clone(),
                final_text: final_text.clone(),
                edited_text: None,
                status: status.to_string(),
                duration_ms: duration_ms as i64,
                speech_ms: speech_ms as i64,
                words: count_words(&final_text),
                lat_asr_ms: lat_asr_ms as i64,
                lat_llm_ms: lat_llm_ms as i64,
                lat_total_ms: lat_total_ms as i64,
                audio_opus: audio_bytes,
                archived: false,
            };
            if let Err(e) = self.store.insert_history(record).await {
                tracing::warn!(error = %e, "failed to persist dictation history");
            }
        }

        // 6. Schedule optional post-insert edit detection
        if let Some(delay) = self.options.post_insert_check_delay
            && matches!(outcome, PasteOutcome::Pasted | PasteOutcome::Typed)
            && !final_text.trim().is_empty()
        {
            self.pending_edit_checks.push(PendingEditCheck {
                inserted_text: final_text.clone(),
                original_before_caret: textbox.text_before_caret.unwrap_or_default(),
                app_name: normalized_app_name(&context),
                deadline: Box::pin(tokio::time::sleep(delay)),
            });
        }

        self.emit(AgamEvent::Final {
            id,
            asr_text,
            cleaned_text,
            final_text,
            engine: asr_engine,
            llm_engine,
            lat_total_ms,
        });
        self.emit(AgamEvent::Inserted { outcome });
        self.set_state(DictationState::Saved);
        self.settle_to_idle().await;
    }

    #[allow(clippy::too_many_arguments)]
    async fn complete_scratchpad(
        &mut self,
        context: AppContext,
        samples: Vec<f32>,
        sample_rate: u32,
        duration_ms: u64,
        speech_ms: u64,
        asr_text: String,
        cleaned_text: String,
        language: Option<String>,
        asr_engine: String,
        hotwords: Vec<String>,
        lat_asr_ms: u64,
        total_started: Instant,
    ) {
        self.set_state(DictationState::Refining);
        let (final_text, llm_engine, lat_llm_ms) = run_refine_with_guardrail(
            Arc::clone(&self.llm_registry),
            self.config.llm.timeout_ms,
            cleaned_text.clone(),
            context.clone(),
            language.clone(),
            hotwords,
            None,
        )
        .await;

        self.set_state(DictationState::Inserting);
        self.last_dictated_text = Some(final_text.clone());

        // Create or append to the active scratchpad note WITHOUT calling Inserter.
        let note_saved = if let Some(note_id) = self.active_scratchpad_note_id.clone() {
            if let Ok(Some(existing)) = self.store.get_note(&note_id).await {
                let updated = if existing.content.trim().is_empty() {
                    final_text.clone()
                } else {
                    format!("{}\n{}", existing.content.trim_end(), final_text)
                };
                self.store
                    .update_note(&existing.id, &existing.title, updated)
                    .await
                    .unwrap_or(false)
            } else {
                false
            }
        } else {
            false
        };

        if !note_saved {
            let note = NoteRecord::new("Scratchpad", &final_text);
            match self.store.create_note(note).await {
                Ok(id) => self.active_scratchpad_note_id = Some(id),
                Err(e) => tracing::warn!(error = %e, "failed to create scratchpad note"),
            }
        }

        let lat_total_ms = total_started.elapsed().as_millis() as u64;
        let id = Uuid::now_v7().to_string();

        if self.config.retention.should_persist() && !final_text.trim().is_empty() {
            let audio_bytes = if !samples.is_empty() {
                tokio::task::spawn_blocking(move || {
                    agam_audio::encode_wav(&samples, sample_rate)
                        .ok()
                        .map(|enc| enc.bytes)
                })
                .await
                .unwrap_or(None)
            } else {
                None
            };
            let record = HistoryRecord {
                id: id.clone(),
                created_at: now_ms(),
                app: "Scratchpad".to_string(),
                window_title: context.window_title.clone(),
                url: context.url.clone(),
                language,
                asr_engine: asr_engine.clone(),
                llm_engine: llm_engine.clone(),
                asr_text: asr_text.clone(),
                cleaned_text: cleaned_text.clone(),
                final_text: final_text.clone(),
                edited_text: None,
                status: "scratchpad".to_string(),
                duration_ms: duration_ms as i64,
                speech_ms: speech_ms as i64,
                words: count_words(&final_text),
                lat_asr_ms: lat_asr_ms as i64,
                lat_llm_ms: lat_llm_ms as i64,
                lat_total_ms: lat_total_ms as i64,
                audio_opus: audio_bytes,
                archived: false,
            };
            let _ = self.store.insert_history(record).await;
        }

        self.emit(AgamEvent::Final {
            id,
            asr_text,
            cleaned_text,
            final_text,
            engine: asr_engine,
            llm_engine,
            lat_total_ms,
        });
        self.emit(AgamEvent::Inserted {
            outcome: PasteOutcome::ClipboardOnly {
                reason: "saved to scratchpad note".into(),
            },
        });
        self.set_state(DictationState::Saved);
        self.settle_to_idle().await;
    }

    async fn complete_polish(
        &mut self,
        context: AppContext,
        textbox: TextBoxInfo,
        target_window_id: Option<u64>,
        instruction: String,
        total_started: Instant,
    ) {
        let selected_text = textbox.selected_text.unwrap_or_default();
        if instruction.trim().is_empty() {
            self.record_polish_early_error(&context, &selected_text, PolishStatus::NoInstructions)
                .await;
            self.emit(AgamEvent::Error {
                stage: "polish".into(),
                message: "no polish instruction spoken".into(),
            });
            self.set_state(DictationState::Error("no polish instruction".into()));
            self.settle_to_idle().await;
            return;
        }

        self.set_state(DictationState::Refining);
        let refiner = self.llm_registry.active();
        let refiner_id = refiner.id().to_string();
        let req = PolishRequest {
            selected_text: selected_text.clone(),
            instruction: instruction.clone(),
            tone: tone_for_category(context.category),
            app_context: context.clone(),
            timeout_ms: self.config.llm.timeout_ms,
        };

        let proc_started = Instant::now();
        let timeout = Duration::from_millis(self.config.llm.timeout_ms.max(1));
        let polish_fut = tokio::time::timeout(timeout, refiner.polish(&req));
        let (status, polished_text, engine_used) = tokio::select! {
            res = polish_fut => match res {
                Ok(Ok(resp)) => (resp.status, strip_thinking_tags(&resp.text), resp.engine),
                Ok(Err(e)) => {
                    tracing::warn!(error = %e, "polish request failed");
                    (PolishStatus::Error, selected_text.clone(), refiner_id)
                }
                Err(_) => {
                    tracing::warn!(
                        timeout_ms = self.config.llm.timeout_ms,
                        "polish request timed out"
                    );
                    (PolishStatus::Timeout, selected_text.clone(), refiner_id)
                }
            },
            cancelled = self.wait_for_cancel() => {
                self.next_request_seq();
                if cancelled {
                    self.set_state(DictationState::Cancelled);
                    self.settle_to_idle().await;
                }
                return;
            }
        };
        let processing_ms = proc_started.elapsed().as_millis() as i64;

        let polish_record = PolishRecord::new(
            normalized_app_name(&context),
            &instruction,
            &selected_text,
            &polished_text,
            polish_status_db_str(status),
            processing_ms,
        );
        let polish_id = self
            .store
            .insert_polish(polish_record)
            .await
            .unwrap_or_else(|_| Uuid::now_v7().to_string());

        if status == PolishStatus::Succeeded {
            self.set_state(DictationState::Inserting);
            self.last_dictated_text = Some(polished_text.clone());
            self.last_dictated_app_name = context.app_name.clone();
            self.last_dictated_window_id = target_window_id;
            let outcome = insert_with_focus_guard(
                Arc::clone(&self.platform),
                polished_text.clone(),
                InsertStrategy::Auto,
                context.app_name.clone(),
                target_window_id,
            )
            .await;
            if matches!(outcome, PasteOutcome::Pasted | PasteOutcome::Typed) {
                self.undo_polish = Some(UndoPolishEntry {
                    polish_id: polish_id.clone(),
                    original_text: selected_text.clone(),
                    target_app_name: context.app_name.clone(),
                    target_window_id,
                });
            }
            let lat_total_ms = total_started.elapsed().as_millis() as u64;
            self.emit(AgamEvent::Final {
                id: polish_id,
                asr_text: instruction,
                cleaned_text: selected_text,
                final_text: polished_text,
                engine: self.asr_registry.active().id().to_string(),
                llm_engine: engine_used,
                lat_total_ms,
            });
            self.emit(AgamEvent::Inserted { outcome });
            self.set_state(DictationState::Saved);
            self.settle_to_idle().await;
        } else {
            self.emit(AgamEvent::Error {
                stage: "polish".into(),
                message: format!("polish ended with status {}", polish_status_db_str(status)),
            });
            self.set_state(DictationState::Idle);
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn complete_command(
        &mut self,
        context: AppContext,
        target_window_id: Option<u64>,
        samples: Vec<f32>,
        sample_rate: u32,
        duration_ms: u64,
        speech_ms: u64,
        asr_text: String,
        instruction: String,
        language: Option<String>,
        asr_engine: String,
        lat_asr_ms: u64,
        total_started: Instant,
    ) {
        self.set_state(DictationState::Refining);
        let refiner = self.llm_registry.active();
        let refiner_id = refiner.id().to_string();

        let llm_started = Instant::now();
        let req = PolishRequest {
            selected_text: "[blank draft]".to_string(),
            instruction: instruction.clone(),
            tone: tone_for_category(context.category),
            app_context: context.clone(),
            timeout_ms: self.config.llm.timeout_ms,
        };
        let timeout = Duration::from_millis(self.config.llm.timeout_ms.max(1));
        let cmd_fut = tokio::time::timeout(timeout, refiner.polish(&req));
        let (final_text, llm_engine) = tokio::select! {
            res = cmd_fut => match res {
                Ok(Ok(resp)) if resp.status == PolishStatus::Succeeded => {
                    let text = strip_thinking_tags(&resp.text);
                    if text.is_empty() {
                        (instruction.clone(), "rules".to_string())
                    } else {
                        (text, resp.engine)
                    }
                }
                Ok(Ok(_)) => (instruction.clone(), refiner_id),
                Ok(Err(e)) => {
                    tracing::warn!(error = %e, "command generation failed; using spoken instruction");
                    (instruction.clone(), "rules".to_string())
                }
                Err(_) => {
                    tracing::warn!(
                        timeout_ms = self.config.llm.timeout_ms,
                        "command generation timed out"
                    );
                    (instruction.clone(), "rules".to_string())
                }
            },
            cancelled = self.wait_for_cancel() => {
                self.next_request_seq();
                if cancelled {
                    self.set_state(DictationState::Cancelled);
                    self.settle_to_idle().await;
                }
                return;
            }
        };
        let lat_llm_ms = llm_started.elapsed().as_millis() as u64;

        self.set_state(DictationState::Inserting);
        self.last_dictated_text = Some(final_text.clone());
        self.last_dictated_app_name = context.app_name.clone();
        self.last_dictated_window_id = target_window_id;
        let outcome = insert_with_focus_guard(
            Arc::clone(&self.platform),
            final_text.clone(),
            InsertStrategy::Auto,
            context.app_name.clone(),
            target_window_id,
        )
        .await;

        let lat_total_ms = total_started.elapsed().as_millis() as u64;
        let id = Uuid::now_v7().to_string();

        if self.config.retention.should_persist() && !final_text.trim().is_empty() {
            let audio_bytes = if !samples.is_empty() {
                tokio::task::spawn_blocking(move || {
                    agam_audio::encode_wav(&samples, sample_rate)
                        .ok()
                        .map(|enc| enc.bytes)
                })
                .await
                .unwrap_or(None)
            } else {
                None
            };
            let record = HistoryRecord {
                id: id.clone(),
                created_at: now_ms(),
                app: normalized_app_name(&context),
                window_title: context.window_title.clone(),
                url: context.url.clone(),
                language,
                asr_engine: asr_engine.clone(),
                llm_engine: llm_engine.clone(),
                asr_text: asr_text.clone(),
                cleaned_text: instruction.clone(),
                final_text: final_text.clone(),
                edited_text: None,
                status: "command".to_string(),
                duration_ms: duration_ms as i64,
                speech_ms: speech_ms as i64,
                words: count_words(&final_text),
                lat_asr_ms: lat_asr_ms as i64,
                lat_llm_ms: lat_llm_ms as i64,
                lat_total_ms: lat_total_ms as i64,
                audio_opus: audio_bytes,
                archived: false,
            };
            let _ = self.store.insert_history(record).await;
        }

        self.emit(AgamEvent::Final {
            id,
            asr_text,
            cleaned_text: instruction,
            final_text,
            engine: asr_engine,
            llm_engine,
            lat_total_ms,
        });
        self.emit(AgamEvent::Inserted { outcome });
        self.set_state(DictationState::Saved);
        self.settle_to_idle().await;
    }

    async fn record_polish_early_error(
        &mut self,
        context: &AppContext,
        selected: &str,
        status: PolishStatus,
    ) {
        let rec = PolishRecord::new(
            normalized_app_name(context),
            "",
            selected,
            "",
            polish_status_db_str(status),
            0,
        );
        let _ = self.store.insert_polish(rec).await;
    }

    async fn run_edit_detection(&mut self, check: PendingEditCheck) {
        let Ok(tb) = self.platform.context().focused_textbox() else {
            return;
        };
        let Some(after) = tb.text_before_caret else {
            return;
        };
        let edited_slice = after
            .strip_prefix(&check.original_before_caret)
            .unwrap_or(&after);
        if edited_slice.trim() == check.inserted_text.trim() {
            return;
        }
        let suggestions = self
            .text_processor
            .suggest_edits(&check.inserted_text, edited_slice);
        for sug in suggestions {
            tracing::debug!(
                app = %check.app_name,
                phrase = %sug.phrase,
                replacement = %sug.replacement,
                "post-insert edit detected"
            );
            let updated = self
                .store
                .increment_dictionary_seen(&sug.phrase)
                .await
                .unwrap_or(false);
            if !updated {
                let mut entry = StoreDictionaryEntry::new(&sug.phrase, &sug.replacement);
                entry.manually_added = false;
                entry.freq_seen = 1;
                entry.last_seen = Some(now_ms());
                let _ = self.store.upsert_dictionary(entry).await;
            }
            self.emit(AgamEvent::DictionarySuggestion {
                phrase: sug.phrase,
                replacement: sug.replacement,
            });
        }
    }

    async fn start_meeting(&mut self, title: Option<String>) {
        if self.active_meeting.is_some() {
            self.emit(AgamEvent::Error {
                stage: "meeting".into(),
                message: "a meeting recording is already active".into(),
            });
            return;
        }

        let session_dir = self.options.meetings_dir.join(Uuid::now_v7().to_string());
        let label = title.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| {
            format!("Meeting {}", chrono::Local::now().format("%Y-%m-%d %H:%M"))
        });
        let app_name = self
            .platform
            .context()
            .active_context()
            .ok()
            .map(|c| c.app_name)
            .filter(|n| !n.is_empty());

        let rec_cfg = RecorderConfig {
            sample_rate: self.config.audio.sample_rate,
            chunk_samples: self.config.audio.sample_rate as usize * 10,
        };
        let recorder = match ChunkedRecorder::start(&session_dir, label, app_name, rec_cfg) {
            Ok(r) => r,
            Err(e) => {
                self.emit(AgamEvent::Error {
                    stage: "meeting".into(),
                    message: format!("failed to start meeting recorder: {e}"),
                });
                return;
            }
        };

        let (mic_tx, mic_rx) = mpsc::channel(256);
        let mic_stream = self
            .audio_capture
            .start(
                self.config.audio.device.as_deref(),
                self.config.audio.sample_rate,
                0,
                mic_tx,
            )
            .ok();
        let mic_rx = mic_stream.as_ref().map(|_| mic_rx);

        let (loop_stream, loop_rx) = if self.loopback_capture.is_available() {
            let (tx, rx) = mpsc::channel(256);
            match self
                .loopback_capture
                .start(self.config.audio.sample_rate, tx)
            {
                Ok(s) => (Some(s), Some(rx)),
                Err(e) => {
                    tracing::warn!(error = %e, "loopback capture failed for meeting");
                    (None, None)
                }
            }
        } else {
            (None, None)
        };

        self.active_meeting = Some(ActiveMeeting {
            recorder,
            mic_stream,
            mic_rx,
            saw_mic_frames: false,
            loop_stream,
            loop_rx,
            saw_loop_frames: false,
        });
    }

    async fn stop_meeting(&mut self) {
        let Some(mut mtg) = self.active_meeting.take() else {
            return;
        };

        // Drain any unread frames buffered on channels before stopping streams.
        if let Some(rx) = &mut mtg.mic_rx {
            while let Ok(frame) = rx.try_recv() {
                mtg.saw_mic_frames = true;
                let _ = mtg.recorder.push_samples(AudioChannel::Mic, &frame.samples);
            }
        }
        if let Some(rx) = &mut mtg.loop_rx {
            while let Ok(frame) = rx.try_recv() {
                mtg.saw_loop_frames = true;
                let _ = mtg
                    .recorder
                    .push_samples(AudioChannel::Loopback, &frame.samples);
            }
        }

        // Only append s.stop() output if live frames were NOT already streamed (avoids 2x audio duplication).
        if let Some(mut s) = mtg.mic_stream.take()
            && let Ok(remaining) = s.stop()
            && !mtg.saw_mic_frames
            && !remaining.is_empty()
        {
            let _ = mtg.recorder.push_samples(AudioChannel::Mic, &remaining);
        }
        if let Some(mut s) = mtg.loop_stream.take()
            && let Ok(remaining) = s.stop()
            && !mtg.saw_loop_frames
            && !remaining.is_empty()
        {
            let _ = mtg
                .recorder
                .push_samples(AudioChannel::Loopback, &remaining);
        }

        let diarizer = Diarizer::new(DiarizationConfig::default(), AcousticEmbedder::new());
        let asr = self.asr_registry.active();
        let refiner = self.llm_registry.active();
        let opts = AsrOptions {
            language: self.config.asr.language.clone(),
            ..Default::default()
        };

        if let Err(e) = finalize_meeting(
            &self.store,
            &mut mtg.recorder,
            &diarizer,
            asr.as_ref(),
            refiner.as_ref(),
            &opts,
            self.config.llm.timeout_ms,
        )
        .await
        {
            self.emit(AgamEvent::Error {
                stage: "meeting".into(),
                message: format!("meeting finalization failed: {e}"),
            });
        }
    }

    async fn rerun_history(&mut self, id: String, asr_id: Option<String>, llm_id: Option<String>) {
        let total_started = Instant::now();
        let record = match self.store.get_history(&id, true).await {
            Ok(Some(r)) => r,
            Ok(None) => {
                self.emit(AgamEvent::Error {
                    stage: "rerun".into(),
                    message: format!("history record '{id}' not found"),
                });
                return;
            }
            Err(e) => {
                self.emit(AgamEvent::Error {
                    stage: "rerun".into(),
                    message: e.to_string(),
                });
                return;
            }
        };

        let Some(audio_bytes) = record.audio_opus else {
            self.emit(AgamEvent::Error {
                stage: "rerun".into(),
                message: format!("history record '{id}' has no stored audio"),
            });
            return;
        };

        let (samples, sr) = match agam_audio::decode_wav(&audio_bytes) {
            Ok(d) => d,
            Err(e) => {
                self.emit(AgamEvent::Error {
                    stage: "rerun".into(),
                    message: format!("failed to decode stored audio: {e}"),
                });
                return;
            }
        };

        let asr_engine = asr_id
            .as_deref()
            .and_then(|aid| self.asr_registry.get(&BackendId::from(aid)))
            .unwrap_or_else(|| self.asr_registry.active());
        let opts = AsrOptions {
            language: record
                .language
                .clone()
                .or_else(|| self.config.asr.language.clone()),
            ..Default::default()
        };
        let transcript = match asr_engine.transcribe(&samples, sr, &opts).await {
            Ok(t) => t,
            Err(e) => {
                self.emit(AgamEvent::Error {
                    stage: "rerun".into(),
                    message: format!("rerun ASR failed: {e}"),
                });
                return;
            }
        };

        let ctx = AppContext {
            app_name: record.app.clone(),
            window_title: record.window_title.clone(),
            url: record.url.clone(),
            ..Default::default()
        };
        let cleaned = self
            .text_processor
            .process(&transcript.text, &ctx, &[], &[], &[])
            .map(|p| p.cleaned_text)
            .unwrap_or_else(|_| transcript.text.clone());

        let refiner = llm_id
            .as_deref()
            .and_then(|lid| self.llm_registry.get(lid))
            .unwrap_or_else(|| self.llm_registry.active());
        let ref_req = RefineRequest {
            raw_text: cleaned.clone(),
            language: transcript.language.clone(),
            tone: tone_for_category(ctx.category),
            app_context: ctx.clone(),
            category: ctx.category,
            dictionary_hints: Vec::new(),
            text_before_caret: None,
            timeout_ms: self.config.llm.timeout_ms,
        };
        let (final_text, used_llm) = match tokio::time::timeout(
            Duration::from_millis(self.config.llm.timeout_ms.max(1)),
            refiner.refine(&ref_req),
        )
        .await
        {
            Ok(Ok(r)) => (strip_thinking_tags(&r.text), r.engine),
            _ => (cleaned.clone(), "rules".to_string()),
        };

        self.emit(AgamEvent::Final {
            id,
            asr_text: transcript.text,
            cleaned_text: cleaned,
            final_text,
            engine: asr_engine.id().to_string(),
            llm_engine: used_llm,
            lat_total_ms: total_started.elapsed().as_millis() as u64,
        });
    }

    async fn run_maintenance(&mut self) {
        if let Err(e) = self.store.prune_audio_blobs(self.config.retention).await {
            tracing::warn!(error = %e, "retention pruning failed");
        }
        if self.config.asr.idle_unload_secs > 0 && self.capture.is_none() {
            let idle = Duration::from_secs(self.config.asr.idle_unload_secs);
            let unloaded = self.asr_registry.unload_idle(idle).await;
            if !unloaded.is_empty() {
                tracing::debug!(?unloaded, "unloaded idle ASR backends");
            }
        }
    }

    fn poll_meetings(&mut self) {
        if self.active_meeting.is_some() {
            return;
        }
        let Ok(apps) = self.platform.mic_monitor().active_mic_apps() else {
            return;
        };
        if apps.is_empty() {
            return;
        }
        let observations: Vec<ProcessObservation> = apps
            .into_iter()
            .map(|process_name| ProcessObservation {
                process_name,
                window_title: None,
                url: None,
                mic_active: true,
            })
            .collect();
        for detected in self.meeting_detector.detect(&observations) {
            self.emit(AgamEvent::MeetingDetected {
                app: detected.app_name,
            });
        }
    }
}

fn build_hotkey_bindings(cfg: &agam_core::HotkeyConfig) -> Vec<HotkeyBinding> {
    let mut bindings = Vec::with_capacity(5);
    let push_binding = |out: &mut Vec<HotkeyBinding>, kind: HotkeyKind, raw: &str| {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        let lower = trimmed.to_ascii_lowercase();
        let (accelerator, double_tap) = if let Some(pos) = lower.find("double-tap") {
            let mut acc = String::with_capacity(trimmed.len());
            acc.push_str(&trimmed[..pos]);
            acc.push_str(&trimmed[pos + "double-tap".len()..]);
            (acc.trim().to_string(), true)
        } else {
            (trimmed.to_string(), false)
        };
        if !accelerator.is_empty() {
            out.push(HotkeyBinding {
                kind,
                accelerator,
                double_tap,
            });
        }
    };

    push_binding(&mut bindings, HotkeyKind::PushToTalk, &cfg.push_to_talk);
    push_binding(&mut bindings, HotkeyKind::HandsFree, &cfg.hands_free);
    push_binding(&mut bindings, HotkeyKind::Polish, &cfg.polish);
    push_binding(&mut bindings, HotkeyKind::Scratchpad, &cfg.scratchpad);
    push_binding(&mut bindings, HotkeyKind::Cancel, &cfg.cancel);
    bindings
}
