use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agam_asr::mock::MockSpeechEngine;
use agam_asr::{BackendId, BackendRegistry, SpeechEngine};
use agam_audio::{AudioCapture, AudioCaptureStream, AudioDeviceInfo, AudioFrame};
use agam_core::{
    AgamError, AgamEvent, AppCategory, AppContext, BackendKind, Config, DictationMode,
    DictationState, PasteOutcome, PolishStatus, Result, TextBoxInfo,
};
use agam_engine::{EngineBuilder, EngineCommand, EngineHandle, EngineOptions};
use agam_llm::{
    PolishRequest, PolishResponse, RefineRequest, RefineResponse, Refiner, RefinerRegistry,
    SummaryRequest, SummaryResponse,
};
use agam_platform::mock::MockPlatform;
use agam_platform::{HotkeyEvent, HotkeyKind, InsertStrategy};
use agam_store::Store;
use async_trait::async_trait;
use tokio::sync::{broadcast, mpsc};

struct MockCaptureStream {
    sample_rate: u32,
    samples: Vec<f32>,
}

impl AudioCaptureStream for MockCaptureStream {
    fn stop(&mut self) -> Result<Vec<f32>> {
        Ok(std::mem::take(&mut self.samples))
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
}

struct MockAudioCapture {
    stop_samples: Mutex<Vec<f32>>,
    frame_tx: Mutex<Option<mpsc::Sender<AudioFrame>>>,
}

impl MockAudioCapture {
    fn with_samples(samples: Vec<f32>) -> Self {
        Self {
            stop_samples: Mutex::new(samples),
            frame_tx: Mutex::new(None),
        }
    }

    fn streaming() -> Self {
        Self {
            stop_samples: Mutex::new(Vec::new()),
            frame_tx: Mutex::new(None),
        }
    }

    async fn push_frame(&self, samples: Vec<f32>, sample_rate: u32) {
        let tx = self.frame_tx.lock().expect("lock").clone();
        if let Some(tx) = tx {
            let rms = AudioFrame::compute_rms(&samples);
            let _ = tx
                .send(AudioFrame {
                    samples,
                    sample_rate,
                    timestamp_ms: 0,
                    rms,
                })
                .await;
        }
    }
}

impl AudioCapture for MockAudioCapture {
    fn list_input_devices(&self) -> Result<Vec<AudioDeviceInfo>> {
        Ok(vec![AudioDeviceInfo {
            id: "mock-mic".into(),
            name: "Mock Mic".into(),
            is_default: true,
            sample_rate: 16_000,
            channels: 1,
        }])
    }

    fn start(
        &self,
        _device_id: Option<&str>,
        target_sample_rate: u32,
        _pre_roll_ms: u32,
        frame_tx: mpsc::Sender<AudioFrame>,
    ) -> Result<Box<dyn AudioCaptureStream>> {
        *self.frame_tx.lock().expect("lock") = Some(frame_tx);
        let samples = self.stop_samples.lock().expect("lock").clone();
        Ok(Box::new(MockCaptureStream {
            sample_rate: target_sample_rate,
            samples,
        }))
    }
}

struct FakeRefiner {
    id: String,
    refine_text: Mutex<Option<String>>,
    refine_delay_ms: Mutex<u64>,
    fail_refine: AtomicBool,
    polish_text: Mutex<String>,
    calls: AtomicUsize,
}

impl FakeRefiner {
    fn new(id: &str) -> Self {
        Self {
            id: id.to_string(),
            refine_text: Mutex::new(None),
            refine_delay_ms: Mutex::new(0),
            fail_refine: AtomicBool::new(false),
            polish_text: Mutex::new(String::new()),
            calls: AtomicUsize::new(0),
        }
    }

    fn with_refine(self, text: impl Into<String>) -> Self {
        *self.refine_text.lock().unwrap() = Some(text.into());
        self
    }

    fn with_polish(self, text: impl Into<String>) -> Self {
        *self.polish_text.lock().unwrap() = text.into();
        self
    }

    fn with_delay_ms(self, ms: u64) -> Self {
        *self.refine_delay_ms.lock().unwrap() = ms;
        self
    }

    fn with_fail(self) -> Self {
        self.fail_refine.store(true, Ordering::Release);
        self
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::Acquire)
    }
}

#[async_trait]
impl Refiner for FakeRefiner {
    fn id(&self) -> &str {
        &self.id
    }

    async fn is_available(&self) -> bool {
        true
    }

    async fn refine(&self, req: &RefineRequest) -> Result<RefineResponse> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        let delay = *self.refine_delay_ms.lock().unwrap();
        if delay > 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        if self.fail_refine.load(Ordering::Acquire) {
            return Err(AgamError::Llm("fake refiner error".into()));
        }
        let text = self
            .refine_text
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| req.raw_text.clone());
        Ok(RefineResponse {
            text,
            engine: self.id.clone(),
            latency_ms: delay,
            used_fallback: false,
        })
    }

    async fn polish(&self, req: &PolishRequest) -> Result<PolishResponse> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        let out = self.polish_text.lock().unwrap().clone();
        let text = if out.is_empty() {
            req.selected_text.clone()
        } else {
            out
        };
        Ok(PolishResponse {
            status: PolishStatus::Succeeded,
            text,
            engine: self.id.clone(),
            latency_ms: 1,
        })
    }

    async fn summarize(&self, _req: &SummaryRequest) -> Result<SummaryResponse> {
        Ok(SummaryResponse {
            overview: "Summary".into(),
            key_points: vec![],
            action_items: vec![],
            engine: self.id.clone(),
            latency_ms: 1,
        })
    }
}

fn editable_platform(app_name: &str, selected: Option<&str>) -> Arc<MockPlatform> {
    let plat = Arc::new(MockPlatform::new());
    let ctx = AppContext {
        app_name: app_name.to_string(),
        category: AppCategory::Docs,
        ..Default::default()
    };
    plat.context.set_context(ctx.clone());
    plat.context.set_textbox(TextBoxInfo {
        is_editable: true,
        selected_text: selected.map(str::to_string),
        text_before_caret: None,
        text_after_caret: None,
        app_context: ctx,
    });
    plat
}

fn voiced_frame(freq: f32, sr: u32, duration_ms: u32, amp: f32) -> Vec<f32> {
    let n = (sr as u64 * duration_ms as u64 / 1000) as usize;
    (0..n)
        .map(|i| amp * (TAU * freq * i as f32 / sr as f32).sin())
        .collect()
}

async fn collect_until<F>(rx: &mut broadcast::Receiver<AgamEvent>, pred: F) -> Vec<AgamEvent>
where
    F: Fn(&AgamEvent) -> bool,
{
    let mut events = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
        if rem.is_zero() {
            panic!("timed out waiting for event; collected: {events:?}");
        }
        match tokio::time::timeout(rem, rx.recv()).await {
            Ok(Ok(ev)) => {
                let done = pred(&ev);
                events.push(ev);
                if done {
                    return events;
                }
            }
            Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
            other => panic!("unexpected recv result {other:?}; collected: {events:?}"),
        }
    }
}

async fn wait_for_state(
    rx: &mut broadcast::Receiver<AgamEvent>,
    target: DictationState,
) -> Vec<AgamEvent> {
    collect_until(
        rx,
        |ev| matches!(ev, AgamEvent::StateChanged { state, .. } if *state == target),
    )
    .await
}

async fn shutdown(handle: EngineHandle, task: tokio::task::JoinHandle<()>) {
    let _ = handle.send(EngineCommand::Shutdown).await;
    let _ = tokio::time::timeout(Duration::from_secs(3), task).await;
}

#[tokio::test]
async fn test_01_full_dictation_happy_path() {
    let plat = editable_platform("Notepad", None);
    let store = Store::open_in_memory().await.unwrap();
    let asr = Arc::new(MockSpeechEngine::new("mock-asr", "um hello world"));
    let asr_reg = Arc::new(BackendRegistry::new(asr));
    let audio = Arc::new(MockAudioCapture::with_samples(voiced_frame(
        220.0, 16_000, 200, 0.3,
    )));

    let mut cfg = Config::default();
    cfg.asr.default = "mock-asr".into();
    cfg.llm.default = "rules".into();

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store.clone())
        .asr_registry(asr_reg)
        .audio_capture(audio)
        .options(EngineOptions {
            meetings_dir: tempfile::tempdir().unwrap().keep(),
            ..Default::default()
        })
        .spawn();

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;

    handle.send(EngineCommand::StopCapture).await.unwrap();
    let events = wait_for_state(&mut rx, DictationState::Idle).await;

    assert!(events.iter().any(|e| matches!(
        e,
        AgamEvent::Final { asr_text, final_text, engine, .. }
        if asr_text == "um hello world" && final_text == "Hello world." && engine == "mock-asr"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        AgamEvent::Inserted {
            outcome: PasteOutcome::Pasted
        }
    )));

    let inserted = plat.inserter.take_inserted();
    assert_eq!(
        inserted,
        vec![("Hello world.".into(), InsertStrategy::Auto)]
    );

    let page = store.list_history(Default::default()).await.unwrap();
    assert_eq!(page.total, 1);
    let rec = store
        .get_history(&page.items[0].id, true)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rec.final_text, "Hello world.");
    assert_eq!(rec.status, "pasted");
    assert!(rec.audio_opus.is_some(), "expected stored WAV audio blob");

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_02_cancel_mid_recording_pastes_nothing() {
    let plat = editable_platform("Editor", None);
    let store = Store::open_in_memory().await.unwrap();
    let asr_reg = Arc::new(BackendRegistry::new(Arc::new(MockSpeechEngine::new(
        "mock-asr",
        "should not appear",
    ))));
    let audio = Arc::new(MockAudioCapture::with_samples(vec![0.1; 1600]));

    let mut cfg = Config::default();
    cfg.asr.default = "mock-asr".into();

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store.clone())
        .asr_registry(asr_reg)
        .audio_capture(audio)
        .spawn();

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;

    handle.send(EngineCommand::Cancel).await.unwrap();
    let events = wait_for_state(&mut rx, DictationState::Idle).await;

    assert!(events.iter().any(|e| matches!(
        e,
        AgamEvent::StateChanged {
            state: DictationState::Cancelled,
            ..
        }
    )));
    assert!(plat.inserter.take_inserted().is_empty());
    assert_eq!(store.count_history(true).await.unwrap(), 0);

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_03_asr_primary_error_falls_back_automatically() {
    let plat = editable_platform("Docs", None);
    let store = Store::open_in_memory().await.unwrap();
    let primary = Arc::new(MockSpeechEngine::new("primary", "bad"));
    primary.set_fail(true);
    let fallback = Arc::new(MockSpeechEngine::new("fallback", "hello from fallback"));

    let asr_reg = Arc::new(BackendRegistry::new(
        primary.clone() as Arc<dyn SpeechEngine>
    ));
    asr_reg.register(fallback.clone() as Arc<dyn SpeechEngine>);
    asr_reg.set_fallback(&BackendId::from("fallback")).unwrap();

    let mut cfg = Config::default();
    cfg.asr.default = "primary".into();
    cfg.asr.fallback = "fallback".into();

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store)
        .asr_registry(asr_reg)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
        .spawn();

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;
    handle.send(EngineCommand::StopCapture).await.unwrap();
    let events = wait_for_state(&mut rx, DictationState::Idle).await;

    assert_eq!(primary.call_count(), 1);
    assert_eq!(fallback.call_count(), 1);
    assert!(events.iter().any(|e| matches!(
        e,
        AgamEvent::Final { final_text, engine, .. }
        if final_text == "Hello from fallback." && engine == "fallback"
    )));

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_04_llm_timeout_falls_back_to_cleaned_text() {
    let plat = editable_platform("Docs", None);
    let store = Store::open_in_memory().await.unwrap();
    let asr_reg = Arc::new(BackendRegistry::new(Arc::new(MockSpeechEngine::new(
        "mock-asr",
        "um ship it today",
    ))));
    let slow_llm = Arc::new(
        FakeRefiner::new("slow-llm")
            .with_delay_ms(400)
            .with_refine("wrong"),
    );
    let llm_reg = Arc::new(RefinerRegistry::new(slow_llm as Arc<dyn Refiner>));

    let mut cfg = Config::default();
    cfg.asr.default = "mock-asr".into();
    cfg.llm.default = "slow-llm".into();
    cfg.llm.timeout_ms = 50;

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store)
        .asr_registry(asr_reg)
        .llm_registry(llm_reg)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
        .spawn();

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;
    handle.send(EngineCommand::StopCapture).await.unwrap();
    let events = wait_for_state(&mut rx, DictationState::Idle).await;

    assert!(events.iter().any(|e| matches!(
        e,
        AgamEvent::Final { cleaned_text, final_text, llm_engine, .. }
        if cleaned_text == "Ship it today." && final_text == "Ship it today." && llm_engine == "rules"
    )));

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_05_not_editable_target_clipboard_fallback_and_paste_last() {
    let plat = Arc::new(MockPlatform::new());
    plat.context.set_textbox(TextBoxInfo {
        is_editable: false,
        selected_text: None,
        text_before_caret: None,
        text_after_caret: None,
        app_context: AppContext {
            app_name: "PDF Viewer".into(),
            category: AppCategory::Other,
            ..Default::default()
        },
    });
    let store = Store::open_in_memory().await.unwrap();
    let asr_reg = Arc::new(BackendRegistry::new(Arc::new(MockSpeechEngine::new(
        "mock-asr",
        "saved text here",
    ))));

    let mut cfg = Config::default();
    cfg.asr.default = "mock-asr".into();

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store)
        .asr_registry(asr_reg)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
        .spawn();

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;
    handle.send(EngineCommand::StopCapture).await.unwrap();
    let events = wait_for_state(&mut rx, DictationState::Idle).await;

    assert!(events.iter().any(|e| matches!(
        e,
        AgamEvent::Inserted {
            outcome: PasteOutcome::ClipboardOnly { .. }
        }
    )));
    let first = plat.inserter.take_inserted();
    assert_eq!(
        first,
        vec![("Saved text here".into(), InsertStrategy::ClipboardOnly)]
    );

    // Now invoke PasteLast once user moves to an editable field.
    handle.send(EngineCommand::PasteLast).await.unwrap();
    collect_until(&mut rx, |e| matches!(e, AgamEvent::Inserted { .. })).await;
    let second = plat.inserter.take_inserted();
    assert_eq!(
        second,
        vec![("Saved text here".into(), InsertStrategy::Auto)]
    );

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_06_polish_and_undo_polish_restores_original_and_marks_db() {
    let original = "this email is kinda rough";
    let polished = "This email has been refined clearly.";
    let plat = editable_platform("Outlook", Some(original));
    let store = Store::open_in_memory().await.unwrap();
    let asr_reg = Arc::new(BackendRegistry::new(Arc::new(MockSpeechEngine::new(
        "mock-asr",
        "make it professional",
    ))));
    let llm = Arc::new(FakeRefiner::new("mock-llm").with_polish(polished));
    let llm_reg = Arc::new(RefinerRegistry::new(llm as Arc<dyn Refiner>));

    let mut cfg = Config::default();
    cfg.asr.default = "mock-asr".into();
    cfg.llm.default = "mock-llm".into();

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store.clone())
        .asr_registry(asr_reg)
        .llm_registry(llm_reg)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
        .spawn();

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Polish,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;
    handle.send(EngineCommand::StopCapture).await.unwrap();
    wait_for_state(&mut rx, DictationState::Idle).await;

    assert_eq!(
        plat.inserter.take_inserted(),
        vec![(polished.into(), InsertStrategy::Auto)]
    );
    let recent = store.list_recent_polish(10).await.unwrap();
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].initial_text, original);
    assert_eq!(recent[0].polished_text, polished);
    assert!(!recent[0].undone);

    // Undo polish
    handle.send(EngineCommand::UndoPolish).await.unwrap();
    collect_until(&mut rx, |e| matches!(e, AgamEvent::Inserted { .. })).await;
    assert_eq!(
        plat.inserter.take_inserted(),
        vec![(original.into(), InsertStrategy::Auto)]
    );
    let recent_after = store.list_recent_polish(10).await.unwrap();
    assert!(recent_after[0].undone);

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_07_command_mode_generates_and_inserts_text() {
    let plat = editable_platform("Mail", None);
    let store = Store::open_in_memory().await.unwrap();
    let asr_reg = Arc::new(BackendRegistry::new(Arc::new(MockSpeechEngine::new(
        "mock-asr",
        "write a brief thank you note",
    ))));
    let llm =
        Arc::new(FakeRefiner::new("cmd-llm").with_polish("Thank you so much for your time today."));
    let llm_reg = Arc::new(RefinerRegistry::new(llm as Arc<dyn Refiner>));

    let mut cfg = Config::default();
    cfg.asr.default = "mock-asr".into();
    cfg.llm.default = "cmd-llm".into();

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store.clone())
        .asr_registry(asr_reg)
        .llm_registry(llm_reg)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
        .spawn();

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Command,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;
    handle.send(EngineCommand::StopCapture).await.unwrap();
    wait_for_state(&mut rx, DictationState::Idle).await;

    assert_eq!(
        plat.inserter.take_inserted(),
        vec![(
            "Thank you so much for your time today.".into(),
            InsertStrategy::Auto
        )]
    );

    let hist = store.list_history(Default::default()).await.unwrap();
    assert_eq!(hist.total, 1);
    assert_eq!(hist.items[0].status, "command");

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_08_scratchpad_creates_and_appends_note_without_inserter() {
    let plat = editable_platform("ExternalApp", None);
    let store = Store::open_in_memory().await.unwrap();
    let asr = Arc::new(MockSpeechEngine::new("mock-asr", "alpha scratchpad note"));
    let asr_reg = Arc::new(BackendRegistry::new(asr));

    let mut cfg = Config::default();
    cfg.asr.default = "mock-asr".into();

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store.clone())
        .asr_registry(asr_reg.clone())
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
        .spawn();

    let mut rx = handle.subscribe();

    // First note entry
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Scratchpad,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;
    handle.send(EngineCommand::StopCapture).await.unwrap();
    wait_for_state(&mut rx, DictationState::Idle).await;

    // Second entry appends to same note
    asr_reg.register(Arc::new(MockSpeechEngine::new(
        "mock-asr",
        "beta scratchpad note",
    )));
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Scratchpad,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;
    handle.send(EngineCommand::StopCapture).await.unwrap();
    wait_for_state(&mut rx, DictationState::Idle).await;

    assert!(
        plat.inserter.take_inserted().is_empty(),
        "scratchpad must not invoke Inserter"
    );

    let notes = store.list_notes(false, 10).await.unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(
        notes[0].content,
        "Alpha scratchpad note.\nBeta scratchpad note."
    );

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_09_hotswap_asr_and_llm_mid_session() {
    let plat = editable_platform("Docs", None);
    let store = Store::open_in_memory().await.unwrap();

    let asr1 = Arc::new(MockSpeechEngine::new("asr-1", "from primary engine"));
    let asr2 = Arc::new(MockSpeechEngine::new("asr-2", "from beta engine"));
    let asr_reg = Arc::new(BackendRegistry::new(asr1 as Arc<dyn SpeechEngine>));
    asr_reg.register(asr2 as Arc<dyn SpeechEngine>);

    let llm1 = Arc::new(FakeRefiner::new("llm-1").with_refine("From alpha engine."));
    let llm2 = Arc::new(FakeRefiner::new("llm-2").with_refine("From beta engine!"));
    let llm_reg = Arc::new(RefinerRegistry::new(llm1.clone() as Arc<dyn Refiner>));
    llm_reg.register(llm2.clone() as Arc<dyn Refiner>);

    let mut cfg = Config::default();
    cfg.asr.default = "asr-1".into();
    cfg.llm.default = "llm-1".into();

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store)
        .asr_registry(asr_reg)
        .llm_registry(llm_reg)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
        .spawn();

    let mut rx = handle.subscribe();

    handle
        .send(EngineCommand::SwitchAsrBackend { id: "asr-2".into() })
        .await
        .unwrap();
    collect_until(
        &mut rx,
        |e| matches!(e, AgamEvent::BackendSwitched { kind: BackendKind::Asr, id } if id == "asr-2"),
    )
    .await;

    handle
        .send(EngineCommand::SwitchLlmBackend { id: "llm-2".into() })
        .await
        .unwrap();
    collect_until(
        &mut rx,
        |e| matches!(e, AgamEvent::BackendSwitched { kind: BackendKind::Llm, id } if id == "llm-2"),
    )
    .await;

    let status = handle.status().await.unwrap();
    assert_eq!(status.active_asr, "asr-2");
    assert_eq!(status.active_llm, "llm-2");

    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;
    handle.send(EngineCommand::StopCapture).await.unwrap();
    let events = wait_for_state(&mut rx, DictationState::Idle).await;

    assert!(events.iter().any(|e| matches!(
        e,
        AgamEvent::Final { engine, llm_engine, final_text, .. }
        if engine == "asr-2" && llm_engine == "llm-2" && final_text == "From beta engine!"
    )));
    assert_eq!(llm1.call_count(), 0);
    assert_eq!(llm2.call_count(), 1);

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_10_hands_free_toggle_and_vad_silence_auto_finalize() {
    let plat = editable_platform("Docs", None);
    let store = Store::open_in_memory().await.unwrap();
    let asr_reg = Arc::new(BackendRegistry::new(Arc::new(MockSpeechEngine::new(
        "mock-asr",
        "auto finalized utterance",
    ))));
    let audio = Arc::new(MockAudioCapture::streaming());

    let mut cfg = Config::default();
    cfg.asr.default = "mock-asr".into();
    cfg.audio.vad_silence_ms = 200;

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store)
        .asr_registry(asr_reg)
        .audio_capture(audio.clone())
        .spawn();

    let mut rx = handle.subscribe();
    handle.send(EngineCommand::ToggleHandsFree).await.unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;

    // Push voiced frames so VAD marks speech detected, then silence exceeding vad_silence_ms.
    let speech = voiced_frame(220.0, 16_000, 20, 0.3);
    for _ in 0..8 {
        audio.push_frame(speech.clone(), 16_000).await;
    }
    let silence = vec![0.0f32; 320]; // 20 ms
    for _ in 0..25 {
        audio.push_frame(silence.clone(), 16_000).await;
    }

    let events = wait_for_state(&mut rx, DictationState::Idle).await;
    assert!(events.iter().any(|e| matches!(
        e,
        AgamEvent::Final { final_text, .. } if final_text == "Auto finalized utterance."
    )));
    assert_eq!(
        plat.inserter.take_inserted(),
        vec![("Auto finalized utterance.".into(), InsertStrategy::Auto)]
    );

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_11_hotkey_arming_cancel_on_short_tap() {
    let plat = editable_platform("Docs", None);
    let store = Store::open_in_memory().await.unwrap();
    let asr_reg = Arc::new(BackendRegistry::new(Arc::new(MockSpeechEngine::new(
        "mock-asr",
        "should not paste",
    ))));

    let mut cfg = Config::default();
    cfg.asr.default = "mock-asr".into();
    cfg.hotkeys.hold_threshold_ms = 500;

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store)
        .asr_registry(asr_reg)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
        .spawn();

    let mut rx = handle.subscribe();
    plat.hotkeys
        .emit(HotkeyEvent::Pressed(HotkeyKind::PushToTalk));
    wait_for_state(&mut rx, DictationState::Arming).await;

    // Release quickly before hold_threshold_ms expires -> cancelled, no recording.
    plat.hotkeys
        .emit(HotkeyEvent::Released(HotkeyKind::PushToTalk));
    let events = wait_for_state(&mut rx, DictationState::Idle).await;
    assert!(events.iter().any(|e| matches!(
        e,
        AgamEvent::StateChanged {
            state: DictationState::Cancelled,
            ..
        }
    )));
    assert!(plat.inserter.take_inserted().is_empty());

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_12_llm_error_falls_back_to_cleaned_text() {
    let plat = editable_platform("Docs", None);
    let store = Store::open_in_memory().await.unwrap();
    let asr_reg = Arc::new(BackendRegistry::new(Arc::new(MockSpeechEngine::new(
        "mock-asr",
        "um keep this exact sentence",
    ))));
    let failing_llm = Arc::new(FakeRefiner::new("err-llm").with_fail());
    let llm_reg = Arc::new(RefinerRegistry::new(failing_llm as Arc<dyn Refiner>));

    let mut cfg = Config::default();
    cfg.asr.default = "mock-asr".into();
    cfg.llm.default = "err-llm".into();

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store)
        .asr_registry(asr_reg)
        .llm_registry(llm_reg)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
        .spawn();

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;
    handle.send(EngineCommand::StopCapture).await.unwrap();
    let events = wait_for_state(&mut rx, DictationState::Idle).await;

    assert!(events.iter().any(|e| matches!(
        e,
        AgamEvent::Final { cleaned_text, final_text, llm_engine, .. }
        if cleaned_text == "Keep this exact sentence."
            && final_text == "Keep this exact sentence."
            && llm_engine == "rules"
    )));

    shutdown(handle, task).await;
}

struct FailingMicCapture;

impl AudioCapture for FailingMicCapture {
    fn list_input_devices(&self) -> Result<Vec<AudioDeviceInfo>> {
        Ok(Vec::new())
    }

    fn start(
        &self,
        _device_id: Option<&str>,
        _target_sample_rate: u32,
        _pre_roll_ms: u32,
        _frame_tx: mpsc::Sender<AudioFrame>,
    ) -> Result<Box<dyn AudioCaptureStream>> {
        Err(AgamError::PermissionDenied(
            "microphone access denied".into(),
        ))
    }
}

struct SlowSpeechEngine {
    id: BackendId,
    delay: Duration,
}

#[async_trait]
impl SpeechEngine for SlowSpeechEngine {
    fn id(&self) -> BackendId {
        self.id.clone()
    }

    fn capabilities(&self) -> agam_asr::AsrCaps {
        agam_asr::AsrCaps {
            streaming: false,
            local: true,
            gpu_accelerated: false,
            timestamps: false,
            supported_languages: vec!["en".into()],
        }
    }

    async fn is_available(&self) -> bool {
        true
    }

    async fn transcribe(
        &self,
        _samples: &[f32],
        _sample_rate: u32,
        _opts: &agam_asr::AsrOptions,
    ) -> Result<agam_asr::Transcript> {
        tokio::time::sleep(self.delay).await;
        Ok(agam_asr::Transcript {
            text: "late transcript".into(),
            language: Some("en".into()),
            duration_ms: 100,
            latency_ms: self.delay.as_millis() as u64,
            engine: self.id.clone(),
            segments: Vec::new(),
        })
    }

    async fn start_stream(
        &self,
        _opts: &agam_asr::AsrOptions,
        _partial_tx: mpsc::Sender<String>,
    ) -> Result<Box<dyn agam_asr::StreamingSession>> {
        Err(AgamError::NotSupported("batch only".into()))
    }
}

#[tokio::test]
async fn test_13_100_rapid_start_stop_cancel_cycles_zero_duplicates() {
    let plat = editable_platform("Editor", None);
    let store = Store::open_in_memory().await.unwrap();
    let asr_reg = Arc::new(BackendRegistry::new(Arc::new(MockSpeechEngine::new(
        "mock-asr", "cycle ok",
    ))));
    let audio = Arc::new(MockAudioCapture::with_samples(vec![0.1; 320]));

    let mut cfg = Config::default();
    cfg.asr.default = "mock-asr".into();
    cfg.llm.default = "off".into();

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store.clone())
        .asr_registry(asr_reg)
        .audio_capture(audio)
        .spawn();

    let mut rx = handle.subscribe();
    let mut expected_inserts = 0usize;

    for i in 0..100usize {
        handle
            .send(EngineCommand::StartCapture {
                mode: DictationMode::Dictation,
            })
            .await
            .unwrap();
        wait_for_state(&mut rx, DictationState::Recording).await;
        if i % 2 == 0 {
            handle.send(EngineCommand::Cancel).await.unwrap();
        } else {
            expected_inserts += 1;
            handle.send(EngineCommand::StopCapture).await.unwrap();
        }
        wait_for_state(&mut rx, DictationState::Idle).await;
    }

    let inserted = plat.inserter.take_inserted();
    assert_eq!(inserted.len(), expected_inserts);
    assert_eq!(
        store.count_history(true).await.unwrap(),
        expected_inserts as u64
    );

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_14_wrong_window_focus_change_falls_back_to_clipboard_only() {
    let plat = editable_platform("Editor", None);
    let store = Store::open_in_memory().await.unwrap();
    let asr = Arc::new(SlowSpeechEngine {
        id: BackendId::from("slow-asr"),
        delay: Duration::from_millis(80),
    });
    let asr_reg = Arc::new(BackendRegistry::new(asr));

    let mut cfg = Config::default();
    cfg.asr.default = "slow-asr".into();
    cfg.llm.default = "off".into();

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store)
        .asr_registry(asr_reg)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
        .spawn();

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;

    // Simulate user switching active app to a different window before transcription finishes.
    handle.send(EngineCommand::StopCapture).await.unwrap();
    wait_for_state(&mut rx, DictationState::Transcribing).await;
    plat.context.set_context(AppContext {
        app_name: "Terminal".into(),
        category: AppCategory::Terminal,
        ..Default::default()
    });

    let events = wait_for_state(&mut rx, DictationState::Idle).await;
    assert!(events.iter().any(|e| matches!(
        e,
        AgamEvent::Inserted {
            outcome: PasteOutcome::ClipboardOnly { .. }
        }
    )));
    assert_eq!(
        plat.inserter.take_inserted(),
        vec![("Late transcript.".into(), InsertStrategy::ClipboardOnly)]
    );

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_15_mic_denied_error_recovers_cleanly_to_idle() {
    let plat = editable_platform("Editor", None);
    let store = Store::open_in_memory().await.unwrap();
    let asr_reg = Arc::new(BackendRegistry::new(Arc::new(MockSpeechEngine::new(
        "mock-asr", "unused",
    ))));

    let mut cfg = Config::default();
    cfg.asr.default = "mock-asr".into();

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store)
        .asr_registry(asr_reg)
        .audio_capture(Arc::new(FailingMicCapture))
        .spawn();

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    let events = wait_for_state(&mut rx, DictationState::Idle).await;
    assert!(events.iter().any(|e| matches!(
        e,
        AgamEvent::Error { stage, .. } if stage == "audio_capture"
    )));
    assert!(plat.inserter.take_inserted().is_empty());

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_16_cancel_mid_transcribe_aborts_without_inserting() {
    let plat = editable_platform("Editor", None);
    let store = Store::open_in_memory().await.unwrap();
    let asr = Arc::new(SlowSpeechEngine {
        id: BackendId::from("slow-asr"),
        delay: Duration::from_secs(3),
    });
    let asr_reg = Arc::new(BackendRegistry::new(asr));

    let mut cfg = Config::default();
    cfg.asr.default = "slow-asr".into();
    cfg.llm.default = "off".into();

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store.clone())
        .asr_registry(asr_reg)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
        .spawn();

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;
    handle.send(EngineCommand::StopCapture).await.unwrap();
    wait_for_state(&mut rx, DictationState::Transcribing).await;

    let started = std::time::Instant::now();
    handle.send(EngineCommand::Cancel).await.unwrap();
    let events = wait_for_state(&mut rx, DictationState::Idle).await;
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "cancel mid-transcribe waited too long: {:?}",
        started.elapsed()
    );
    assert!(events.iter().any(|e| matches!(
        e,
        AgamEvent::StateChanged {
            state: DictationState::Cancelled,
            ..
        }
    )));
    assert!(plat.inserter.take_inserted().is_empty());
    assert_eq!(store.count_history(true).await.unwrap(), 0);

    shutdown(handle, task).await;
}

struct CountingMicCapture {
    starts: Arc<AtomicUsize>,
}

impl AudioCapture for CountingMicCapture {
    fn list_input_devices(&self) -> Result<Vec<AudioDeviceInfo>> {
        Ok(Vec::new())
    }

    fn start(
        &self,
        _device_id: Option<&str>,
        sr: u32,
        _pre_roll_ms: u32,
        _frame_tx: mpsc::Sender<AudioFrame>,
    ) -> Result<Box<dyn AudioCaptureStream>> {
        self.starts.fetch_add(1, Ordering::AcqRel);
        Ok(Box::new(MockCaptureStream {
            sample_rate: sr,
            samples: vec![0.1; 320],
        }))
    }
}

#[tokio::test]
async fn test_17_dictation_blocked_when_asr_unavailable() {
    let plat = editable_platform("Editor", None);
    let store = Store::open_in_memory().await.unwrap();
    let unavailable = Arc::new(agam_engine::UnavailableSpeechEngine::new(
        "whisper-base",
        "not installed",
    ));
    let asr_reg = Arc::new(BackendRegistry::new(unavailable));
    let mic_starts = Arc::new(AtomicUsize::new(0));
    let audio = Arc::new(CountingMicCapture {
        starts: Arc::clone(&mic_starts),
    });

    let cfg = Config::default();
    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store.clone())
        .asr_registry(asr_reg)
        .audio_capture(audio)
        .spawn();

    let status = handle.status().await.unwrap();
    assert!(!status.asr_available);

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    let events = collect_until(&mut rx, |e| {
        matches!(
            e,
            AgamEvent::Error { stage, .. } if stage == "asr_unavailable"
        )
    })
    .await;

    assert!(events.iter().any(|e| matches!(
        e,
        AgamEvent::Error { stage, .. } if stage == "asr_unavailable"
    )));
    assert_eq!(
        mic_starts.load(Ordering::Acquire),
        0,
        "mic must not open when ASR unavailable"
    );
    assert!(plat.inserter.take_inserted().is_empty());
    assert_eq!(store.count_history(true).await.unwrap(), 0);

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_18_legacy_sherpa_parakeet_auto_falls_back_to_installed_engine() {
    let plat = editable_platform("Editor", None);
    let store = Store::open_in_memory().await.unwrap();
    let legacy = Arc::new(agam_engine::UnavailableSpeechEngine::new(
        "sherpa-parakeet",
        "not compiled",
    ));
    let installed = Arc::new(MockSpeechEngine::new("whisper-base", "ready"));
    let asr_reg = Arc::new(BackendRegistry::new(legacy));
    asr_reg.register(installed);

    let mut cfg = Config::default();
    cfg.asr.default = "sherpa-parakeet".into();

    let (handle, task) = EngineBuilder::new(cfg, plat, store)
        .asr_registry(asr_reg)
        .spawn();

    let status = handle.status().await.unwrap();
    assert!(status.asr_available);
    assert_eq!(status.active_asr, "whisper-base");

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_19_cancel_during_refine_produces_zero_delayed_insertions() {
    let plat = editable_platform("Editor", None);
    let store = Store::open_in_memory().await.unwrap();
    let asr_reg = Arc::new(BackendRegistry::new(Arc::new(MockSpeechEngine::new(
        "mock-asr",
        "should never paste",
    ))));
    let slow_llm = Arc::new(
        FakeRefiner::new("slow-llm")
            .with_delay_ms(3_000)
            .with_refine("late refined output"),
    );
    let llm_reg = Arc::new(RefinerRegistry::new(slow_llm as Arc<dyn Refiner>));

    let mut cfg = Config::default();
    cfg.asr.default = "mock-asr".into();
    cfg.llm.default = "slow-llm".into();
    cfg.llm.timeout_ms = 5_000;

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store.clone())
        .asr_registry(asr_reg)
        .llm_registry(llm_reg)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
        .spawn();

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;
    handle.send(EngineCommand::StopCapture).await.unwrap();
    wait_for_state(&mut rx, DictationState::Refining).await;

    let started = std::time::Instant::now();
    handle.send(EngineCommand::Cancel).await.unwrap();
    let events = wait_for_state(&mut rx, DictationState::Idle).await;
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(events.iter().any(|e| matches!(
        e,
        AgamEvent::StateChanged {
            state: DictationState::Cancelled,
            ..
        }
    )));
    assert!(plat.inserter.take_inserted().is_empty());
    assert_eq!(store.count_history(true).await.unwrap(), 0);

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_20_focus_change_prevents_paste_across_polish_command_and_undo_polish() {
    // Polish focus guard
    {
        let plat = editable_platform("Outlook", Some("rough draft"));
        let store = Store::open_in_memory().await.unwrap();
        let asr = Arc::new(SlowSpeechEngine {
            id: BackendId::from("slow-asr"),
            delay: Duration::from_millis(60),
        });
        let asr_reg = Arc::new(BackendRegistry::new(asr));
        let llm = Arc::new(FakeRefiner::new("mock-llm").with_polish("Polished draft."));
        let llm_reg = Arc::new(RefinerRegistry::new(llm as Arc<dyn Refiner>));

        let mut cfg = Config::default();
        cfg.asr.default = "slow-asr".into();
        cfg.llm.default = "mock-llm".into();

        let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store)
            .asr_registry(asr_reg)
            .llm_registry(llm_reg)
            .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
            .spawn();

        let mut rx = handle.subscribe();
        handle
            .send(EngineCommand::StartCapture {
                mode: DictationMode::Polish,
            })
            .await
            .unwrap();
        wait_for_state(&mut rx, DictationState::Recording).await;
        handle.send(EngineCommand::StopCapture).await.unwrap();
        wait_for_state(&mut rx, DictationState::Transcribing).await;
        plat.context.set_context(AppContext {
            app_name: "Terminal".into(),
            category: AppCategory::Terminal,
            ..Default::default()
        });

        let events = wait_for_state(&mut rx, DictationState::Idle).await;
        assert!(events.iter().any(|e| matches!(
            e,
            AgamEvent::Inserted {
                outcome: PasteOutcome::ClipboardOnly { .. }
            }
        )));
        assert_eq!(
            plat.inserter.take_inserted(),
            vec![("Polished draft.".into(), InsertStrategy::ClipboardOnly)]
        );
        shutdown(handle, task).await;
    }

    // Command focus guard
    {
        let plat = editable_platform("Mail", None);
        let store = Store::open_in_memory().await.unwrap();
        let asr = Arc::new(SlowSpeechEngine {
            id: BackendId::from("slow-asr"),
            delay: Duration::from_millis(60),
        });
        let asr_reg = Arc::new(BackendRegistry::new(asr));
        let llm = Arc::new(FakeRefiner::new("cmd-llm").with_polish("Generated command text."));
        let llm_reg = Arc::new(RefinerRegistry::new(llm as Arc<dyn Refiner>));

        let mut cfg = Config::default();
        cfg.asr.default = "slow-asr".into();
        cfg.llm.default = "cmd-llm".into();

        let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store)
            .asr_registry(asr_reg)
            .llm_registry(llm_reg)
            .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
            .spawn();

        let mut rx = handle.subscribe();
        handle
            .send(EngineCommand::StartCapture {
                mode: DictationMode::Command,
            })
            .await
            .unwrap();
        wait_for_state(&mut rx, DictationState::Recording).await;
        handle.send(EngineCommand::StopCapture).await.unwrap();
        wait_for_state(&mut rx, DictationState::Transcribing).await;
        plat.context.set_context(AppContext {
            app_name: "Slack".into(),
            category: AppCategory::Chat,
            ..Default::default()
        });

        let events = wait_for_state(&mut rx, DictationState::Idle).await;
        assert!(events.iter().any(|e| matches!(
            e,
            AgamEvent::Inserted {
                outcome: PasteOutcome::ClipboardOnly { .. }
            }
        )));
        assert_eq!(
            plat.inserter.take_inserted(),
            vec![(
                "Generated command text.".into(),
                InsertStrategy::ClipboardOnly
            )]
        );
        shutdown(handle, task).await;
    }

    // UndoPolish focus guard
    {
        let plat = editable_platform("Outlook", Some("original text"));
        let store = Store::open_in_memory().await.unwrap();
        let asr_reg = Arc::new(BackendRegistry::new(Arc::new(MockSpeechEngine::new(
            "mock-asr",
            "tighten it",
        ))));
        let llm = Arc::new(FakeRefiner::new("mock-llm").with_polish("Tightened."));
        let llm_reg = Arc::new(RefinerRegistry::new(llm as Arc<dyn Refiner>));

        let mut cfg = Config::default();
        cfg.asr.default = "mock-asr".into();
        cfg.llm.default = "mock-llm".into();

        let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store.clone())
            .asr_registry(asr_reg)
            .llm_registry(llm_reg)
            .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
            .spawn();

        let mut rx = handle.subscribe();
        handle
            .send(EngineCommand::StartCapture {
                mode: DictationMode::Polish,
            })
            .await
            .unwrap();
        wait_for_state(&mut rx, DictationState::Recording).await;
        handle.send(EngineCommand::StopCapture).await.unwrap();
        wait_for_state(&mut rx, DictationState::Idle).await;
        let _ = plat.inserter.take_inserted();

        // Switch focus to a different app before invoking UndoPolish.
        plat.context.set_context(AppContext {
            app_name: "Browser".into(),
            category: AppCategory::Browser,
            ..Default::default()
        });
        handle.send(EngineCommand::UndoPolish).await.unwrap();
        let events = collect_until(&mut rx, |e| matches!(e, AgamEvent::Inserted { .. })).await;
        assert!(events.iter().any(|e| matches!(
            e,
            AgamEvent::Inserted {
                outcome: PasteOutcome::ClipboardOnly { .. }
            }
        )));
        assert_eq!(
            plat.inserter.take_inserted(),
            vec![("original text".into(), InsertStrategy::ClipboardOnly)]
        );
        let recent = store.list_recent_polish(1).await.unwrap();
        assert!(
            !recent[0].undone,
            "should not mark undone when focus shifted to ClipboardOnly"
        );
        shutdown(handle, task).await;
    }
}

#[tokio::test]
async fn test_21_engine_registers_hotkeys_on_startup_and_reloads_on_config_change() {
    let plat = editable_platform("Notepad", Some(""));
    let store = Store::open_in_memory().await.unwrap();
    let cfg = Config::default();

    let (handle, task) = EngineBuilder::new(cfg.clone(), plat.clone(), store)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
        .spawn();

    // Wait until Engine::run() finishes startup registration.
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if !plat.hotkeys.registered_bindings().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("engine should register global hotkeys on startup");

    let initial = plat.hotkeys.registered_bindings();
    assert_eq!(initial.len(), 5, "expected all 5 hotkey bindings");
    assert_eq!(initial[0].kind, HotkeyKind::PushToTalk);
    assert_eq!(initial[0].accelerator, "Ctrl+Super");
    assert!(!initial[0].double_tap);
    assert_eq!(initial[1].kind, HotkeyKind::HandsFree);
    assert_eq!(initial[1].accelerator, "Ctrl+Super");
    assert!(initial[1].double_tap);
    assert_eq!(initial[2].kind, HotkeyKind::Polish);
    assert_eq!(initial[3].kind, HotkeyKind::Scratchpad);
    assert_eq!(initial[4].kind, HotkeyKind::Cancel);
    assert_eq!(initial[4].accelerator, "Escape");

    // ReloadConfig with push_to_talk = "Alt" re-registers immediately.
    let mut updated_cfg = cfg;
    updated_cfg.hotkeys.push_to_talk = "Alt".into();
    updated_cfg.hotkeys.hold_threshold_ms = 220;
    handle
        .send(EngineCommand::ReloadConfig(Box::new(updated_cfg)))
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let cur = plat.hotkeys.registered_bindings();
            if cur
                .iter()
                .any(|b| b.kind == HotkeyKind::PushToTalk && b.accelerator == "Alt")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("ReloadConfig should re-register PushToTalk with Alt");

    let reloaded = plat.hotkeys.registered_bindings();
    assert_eq!(reloaded.len(), 5);
    assert!(
        reloaded
            .iter()
            .any(|b| b.kind == HotkeyKind::PushToTalk && b.accelerator == "Alt")
    );

    shutdown(handle, task).await;
}

struct DelayedMockAsr {
    delay: Duration,
    text: String,
}

#[async_trait]
impl SpeechEngine for DelayedMockAsr {
    fn id(&self) -> BackendId {
        BackendId::from("delayed-asr")
    }

    fn capabilities(&self) -> agam_asr::AsrCaps {
        agam_asr::AsrCaps {
            streaming: false,
            local: true,
            gpu_accelerated: false,
            timestamps: false,
            supported_languages: vec!["en".into()],
        }
    }

    async fn is_available(&self) -> bool {
        true
    }

    async fn transcribe(
        &self,
        _samples: &[f32],
        sample_rate: u32,
        _opts: &agam_asr::AsrOptions,
    ) -> Result<agam_asr::Transcript> {
        tokio::time::sleep(self.delay).await;
        Ok(agam_asr::Transcript {
            text: self.text.clone(),
            language: Some("en".into()),
            duration_ms: (800_u64 * 1000) / u64::from(sample_rate.max(1)),
            latency_ms: self.delay.as_millis() as u64,
            engine: self.id(),
            segments: Vec::new(),
        })
    }

    async fn start_stream(
        &self,
        _opts: &agam_asr::AsrOptions,
        _partial_tx: mpsc::Sender<String>,
    ) -> Result<Box<dyn agam_asr::StreamingSession>> {
        Err(AgamError::NotSupported("batch only".into()))
    }

    async fn unload(&self) -> Result<()> {
        Ok(())
    }
}

struct DelayedRefiner {
    delay: Duration,
    prefix: String,
}

#[async_trait]
impl Refiner for DelayedRefiner {
    fn id(&self) -> &str {
        "delayed-llm"
    }

    async fn is_available(&self) -> bool {
        true
    }

    async fn refine(&self, req: &RefineRequest) -> Result<RefineResponse> {
        tokio::time::sleep(self.delay).await;
        Ok(RefineResponse {
            text: format!("{}{}", self.prefix, req.raw_text),
            engine: "delayed-llm".into(),
            latency_ms: self.delay.as_millis() as u64,
            used_fallback: false,
        })
    }

    async fn polish(&self, req: &PolishRequest) -> Result<PolishResponse> {
        tokio::time::sleep(self.delay).await;
        Ok(PolishResponse {
            status: PolishStatus::Succeeded,
            text: format!("{}{}", self.prefix, req.selected_text),
            engine: "delayed-llm".into(),
            latency_ms: self.delay.as_millis() as u64,
        })
    }

    async fn summarize(&self, _req: &SummaryRequest) -> Result<SummaryResponse> {
        Err(AgamError::NotSupported("unused".into()))
    }
}

#[tokio::test]
async fn test_22_cancel_during_refine_emits_no_late_insert_and_next_dictation_works() {
    let plat = editable_platform("Notepad", Some(""));
    let store = Store::open_in_memory().await.unwrap();
    let asr_reg = Arc::new(BackendRegistry::new(Arc::new(MockSpeechEngine::new(
        "mock-asr",
        "stale dictation",
    ))));
    let llm_reg = Arc::new(RefinerRegistry::new(Arc::new(DelayedRefiner {
        delay: Duration::from_millis(250),
        prefix: "".into(),
    }) as Arc<dyn Refiner>));

    let mut cfg = Config::default();
    cfg.asr.default = "mock-asr".into();
    cfg.llm.default = "delayed-llm".into();

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store.clone())
        .asr_registry(asr_reg)
        .llm_registry(llm_reg)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
        .spawn();

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;
    handle.send(EngineCommand::StopCapture).await.unwrap();
    wait_for_state(&mut rx, DictationState::Refining).await;

    // Cancel mid-refinement -> must emit zero insertions even after refiner delay elapses.
    handle.send(EngineCommand::Cancel).await.unwrap();
    wait_for_state(&mut rx, DictationState::Cancelled).await;
    wait_for_state(&mut rx, DictationState::Idle).await;
    tokio::time::sleep(Duration::from_millis(320)).await;
    assert!(
        plat.inserter.take_inserted().is_empty(),
        "cancelled refinement must never insert late text"
    );

    // Next dictation completes cleanly.
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;
    handle.send(EngineCommand::StopCapture).await.unwrap();
    wait_for_state(&mut rx, DictationState::Idle).await;
    assert_eq!(plat.inserter.take_inserted().len(), 1);

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_23_target_window_switch_during_transcribe_routes_to_clipboard_only() {
    let plat = editable_platform("Editor", Some(""));
    let store = Store::open_in_memory().await.unwrap();
    let asr_reg = Arc::new(BackendRegistry::new(Arc::new(DelayedMockAsr {
        delay: Duration::from_millis(200),
        text: "hello delayed world".into(),
    })));
    let mut cfg = Config::default();
    cfg.asr.default = "delayed-asr".into();
    cfg.llm.default = "rules".into();

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store)
        .asr_registry(asr_reg)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
        .spawn();

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;
    handle.send(EngineCommand::StopCapture).await.unwrap();
    wait_for_state(&mut rx, DictationState::Transcribing).await;

    // Switch foreground target while transcription is still running.
    plat.context.set_context(AppContext {
        app_name: "Slack".into(),
        category: AppCategory::Chat,
        ..Default::default()
    });

    let events = collect_until(&mut rx, |e| matches!(e, AgamEvent::Inserted { .. })).await;
    assert!(events.iter().any(|e| matches!(
        e,
        AgamEvent::Inserted {
            outcome: PasteOutcome::ClipboardOnly { .. }
        }
    )));
    assert_eq!(
        plat.inserter.take_inserted(),
        vec![("Hello delayed world.".into(), InsertStrategy::ClipboardOnly)]
    );

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_24_startup_recovers_interrupted_meeting_once_without_duplicates() {
    let tmp = tempfile::tempdir().unwrap();
    let meetings_dir = tmp.path().join("meetings");
    let session_dir = meetings_dir.join("crashed-session-1");

    // Simulate a crash mid-session: flushed mic + loopback chunks, corrupt orphan chunk,
    // Tamil/Unicode title, manifest left in Recording state.
    let mut rec = agam_meeting::ChunkedRecorder::start(
        &session_dir,
        "வணக்கம் Weekly Sync",
        Some("Zoom".into()),
        agam_meeting::RecorderConfig {
            sample_rate: 16_000,
            chunk_samples: 400,
        },
    )
    .unwrap();
    rec.push_samples(agam_meeting::AudioChannel::Mic, &vec![0.1_f32; 400])
        .unwrap();
    rec.push_samples(agam_meeting::AudioChannel::Loopback, &vec![0.05_f32; 400])
        .unwrap();
    // Write a corrupt orphaned WAV chunk on disk before "crash".
    std::fs::write(session_dir.join("mic_000002.wav"), b"not-a-valid-wav").unwrap();
    let expected_meeting_id = rec.manifest().meeting_id.clone();
    drop(rec);

    let store = Store::open_in_memory().await.unwrap();
    let plat = editable_platform("Notepad", Some(""));

    // Startup #1 recovers the interrupted session once and persists a single record.
    let (h1, t1) = EngineBuilder::new(Config::default(), plat.clone(), store.clone())
        .meetings_dir(meetings_dir.clone())
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![])))
        .spawn();
    tokio::time::sleep(Duration::from_millis(120)).await;
    shutdown(h1, t1).await;

    let meetings_after_1 = store.list_meetings(20).await.unwrap();
    assert_eq!(
        meetings_after_1.len(),
        1,
        "startup #1 should recover 1 meeting"
    );
    let recovered = &meetings_after_1[0];
    assert_eq!(recovered.id, expected_meeting_id);
    assert_eq!(recovered.title, "வணக்கம் Weekly Sync");
    let summary = recovered.summary_md.as_deref().unwrap_or("");
    assert!(summary.contains("Recovered interrupted meeting session"));
    assert!(summary.contains("mic_000002.wav"));

    // Verify markdown export preserves Tamil title, non-Latin text, and ordering note.
    let started_at = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(recovered.started_at)
        .unwrap_or_else(chrono::Utc::now);
    let md = agam_meeting::export_markdown(
        &agam_meeting::ExportMetadata {
            title: recovered.title.clone(),
            started_at,
            duration_ms: 50,
            app_name: Some("Zoom".into()),
        },
        &[agam_meeting::DiarizedSegment {
            speaker_id: Some("spk_you".into()),
            speaker_label: "You".into(),
            start_ms: 0,
            end_ms: 25,
            text: "வணக்கம் team".into(),
            is_self: true,
        }],
        Some(&agam_meeting::MeetingSummary {
            meeting_id: recovered.id.clone(),
            overview: summary.to_string(),
            key_points: Vec::new(),
            decisions: Vec::new(),
            action_items: Vec::new(),
            engine: "recovery".into(),
        }),
    );
    assert!(md.contains("வணக்கம் Weekly Sync"));
    assert!(md.contains("வணக்கம் team"));
    assert!(md.contains("mic_000002.wav"));

    // Startup #2 against same meetings_dir + Store must create ZERO duplicate records.
    let (h2, t2) = EngineBuilder::new(Config::default(), plat, store.clone())
        .meetings_dir(meetings_dir)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![])))
        .spawn();
    tokio::time::sleep(Duration::from_millis(120)).await;
    shutdown(h2, t2).await;

    let meetings_after_2 = store.list_meetings(20).await.unwrap();
    assert_eq!(
        meetings_after_2.len(),
        1,
        "startup #2 must NOT duplicate recovered meeting"
    );
}

use agam_asr::{AsrOptions, StreamingSession, Transcript};

struct RecordingStreamingEngine {
    id: BackendId,
    finishes: Arc<AtomicUsize>,
    cancels: Arc<AtomicUsize>,
    batch_calls: Arc<AtomicUsize>,
}

struct RecordingStreamSession {
    id: BackendId,
    partial_tx: mpsc::Sender<String>,
    finishes: Arc<AtomicUsize>,
    cancels: Arc<AtomicUsize>,
}

#[async_trait]
impl StreamingSession for RecordingStreamSession {
    async fn push_audio(&mut self, _samples: &[f32], _sample_rate: u32) -> Result<()> {
        let _ = self.partial_tx.try_send("live partial text".into());
        Ok(())
    }

    async fn finish(self: Box<Self>) -> Result<Transcript> {
        self.finishes.fetch_add(1, Ordering::AcqRel);
        Ok(Transcript {
            text: "final second pass text".into(),
            language: Some("en".into()),
            duration_ms: 200,
            latency_ms: 5,
            engine: self.id,
            segments: Vec::new(),
        })
    }

    fn cancel(self: Box<Self>) {
        self.cancels.fetch_add(1, Ordering::AcqRel);
    }
}

#[async_trait]
impl SpeechEngine for RecordingStreamingEngine {
    fn id(&self) -> BackendId {
        self.id.clone()
    }

    fn capabilities(&self) -> agam_asr::AsrCaps {
        agam_asr::AsrCaps {
            streaming: true,
            local: true,
            gpu_accelerated: false,
            timestamps: true,
            supported_languages: vec!["en".into()],
        }
    }

    async fn is_available(&self) -> bool {
        true
    }

    async fn transcribe(
        &self,
        _samples: &[f32],
        _sample_rate: u32,
        _opts: &AsrOptions,
    ) -> Result<Transcript> {
        self.batch_calls.fetch_add(1, Ordering::AcqRel);
        Ok(Transcript {
            text: "batch fallback".into(),
            language: Some("en".into()),
            duration_ms: 200,
            latency_ms: 10,
            engine: self.id.clone(),
            segments: Vec::new(),
        })
    }

    async fn start_stream(
        &self,
        _opts: &AsrOptions,
        partial_tx: mpsc::Sender<String>,
    ) -> Result<Box<dyn StreamingSession>> {
        Ok(Box::new(RecordingStreamSession {
            id: self.id.clone(),
            partial_tx,
            finishes: Arc::clone(&self.finishes),
            cancels: Arc::clone(&self.cancels),
        }))
    }
}

#[tokio::test]
async fn test_25_streaming_finish_used_without_redundant_batch_pass() {
    let finishes = Arc::new(AtomicUsize::new(0));
    let cancels = Arc::new(AtomicUsize::new(0));
    let batch_calls = Arc::new(AtomicUsize::new(0));
    let eng = Arc::new(RecordingStreamingEngine {
        id: BackendId::from("tinyasr-mock"),
        finishes: Arc::clone(&finishes),
        cancels: Arc::clone(&cancels),
        batch_calls: Arc::clone(&batch_calls),
    });

    let plat = editable_platform("Editor", None);
    let store = Store::open_in_memory().await.unwrap();
    let asr_reg = Arc::new(BackendRegistry::new(eng));
    let mut cfg = Config::default();
    cfg.asr.default = "tinyasr-mock".into();
    cfg.asr.streaming_partials = true;

    let (handle, task) = EngineBuilder::new(cfg, plat.clone(), store)
        .asr_registry(asr_reg)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 640])))
        .spawn();

    let status = handle.status().await.unwrap();
    assert!(status.active_asr_streaming);

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;
    tokio::time::sleep(Duration::from_millis(30)).await;
    handle.send(EngineCommand::StopCapture).await.unwrap();
    let events = wait_for_state(&mut rx, DictationState::Idle).await;

    assert_eq!(
        finishes.load(Ordering::Acquire),
        1,
        "finish() must run once"
    );
    assert_eq!(cancels.load(Ordering::Acquire), 0, "cancel() must not run");
    assert_eq!(
        batch_calls.load(Ordering::Acquire),
        0,
        "batch transcribe() must NOT run when streaming finish() succeeded"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgamEvent::Final { asr_text, .. } if asr_text == "final second pass text")),
        "expected streaming finish transcript in Final event"
    );

    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_26_audio_level_not_double_normalized() {
    let plat = editable_platform("Editor", None);
    let store = Store::open_in_memory().await.unwrap();
    let asr_reg = Arc::new(BackendRegistry::new(Arc::new(MockSpeechEngine::new(
        "mock-asr", "ok",
    ))));
    let mut cfg = Config::default();
    cfg.asr.default = "mock-asr".into();
    cfg.asr.streaming_partials = false;

    struct RawRmsCapture;
    impl AudioCapture for RawRmsCapture {
        fn list_input_devices(&self) -> Result<Vec<AudioDeviceInfo>> {
            Ok(Vec::new())
        }
        fn start(
            &self,
            _: Option<&str>,
            sr: u32,
            _: u32,
            frame_tx: mpsc::Sender<AudioFrame>,
        ) -> Result<Box<dyn AudioCaptureStream>> {
            let _ = frame_tx.try_send(AudioFrame {
                samples: vec![0.05; 320],
                sample_rate: sr,
                timestamp_ms: 0,
                rms: 0.42, // already normalized to 0..=1 by RmsMeter
            });
            Ok(Box::new(MockCaptureStream {
                sample_rate: sr,
                samples: vec![0.05; 320],
            }))
        }
    }

    let (handle, task) = EngineBuilder::new(cfg, plat, store)
        .asr_registry(asr_reg)
        .audio_capture(Arc::new(RawRmsCapture))
        .spawn();

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    let events = collect_until(&mut rx, |e| matches!(e, AgamEvent::AudioLevel(_))).await;
    let level = events
        .iter()
        .find_map(|e| match e {
            AgamEvent::AudioLevel(v) => Some(*v),
            _ => None,
        })
        .expect("AudioLevel emitted");
    assert!(
        (level - 0.42).abs() < 1e-4,
        "expected raw normalized level 0.42 without double dBFS mapping, got {level}"
    );
    handle.send(EngineCommand::Cancel).await.unwrap();
    wait_for_state(&mut rx, DictationState::Idle).await;
    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_27_get_status_replies_during_transcribing_wait_for_cancel() {
    let plat = editable_platform("Editor", None);
    let store = Store::open_in_memory().await.unwrap();
    let asr = Arc::new(SlowSpeechEngine {
        id: BackendId::from("slow-asr"),
        delay: Duration::from_secs(2),
    });
    let asr_reg = Arc::new(BackendRegistry::new(asr));
    let mut cfg = Config::default();
    cfg.asr.default = "slow-asr".into();
    cfg.asr.streaming_partials = false;

    let (handle, task) = EngineBuilder::new(cfg, plat, store)
        .asr_registry(asr_reg)
        .audio_capture(Arc::new(MockAudioCapture::with_samples(vec![0.1; 800])))
        .spawn();

    let mut rx = handle.subscribe();
    handle
        .send(EngineCommand::StartCapture {
            mode: DictationMode::Dictation,
        })
        .await
        .unwrap();
    wait_for_state(&mut rx, DictationState::Recording).await;
    handle.send(EngineCommand::StopCapture).await.unwrap();
    wait_for_state(&mut rx, DictationState::Transcribing).await;

    let status = tokio::time::timeout(Duration::from_millis(300), handle.status())
        .await
        .expect("GetStatus must not hang during transcribing")
        .expect("GetStatus must return Ok");
    assert_eq!(status.state, DictationState::Transcribing);

    handle.send(EngineCommand::Cancel).await.unwrap();
    wait_for_state(&mut rx, DictationState::Idle).await;
    shutdown(handle, task).await;
}

#[tokio::test]
async fn test_28_reconcile_prefers_tinyasr_over_alphabetical_engine() {
    let plat = editable_platform("Editor", None);
    let store = Store::open_in_memory().await.unwrap();
    let unavailable = Arc::new(agam_engine::UnavailableSpeechEngine::new(
        "missing-default",
        "not installed",
    ));
    let alpha_other = Arc::new(MockSpeechEngine::new("aaa-other", "from alpha"));
    let tinyasr = Arc::new(MockSpeechEngine::new("tinyasr-en", "from tinyasr"));

    let asr_reg = Arc::new(BackendRegistry::new(unavailable));
    asr_reg.register(alpha_other);
    asr_reg.register(tinyasr);

    let mut cfg = Config::default();
    cfg.asr.default = "missing-default".into();
    cfg.asr.fallback = "missing-fallback".into();

    let (handle, task) = EngineBuilder::new(cfg, plat, store)
        .asr_registry(asr_reg)
        .spawn();

    let status = handle.status().await.unwrap();
    assert!(status.asr_available);
    assert_eq!(status.active_asr, "tinyasr-en");

    shutdown(handle, task).await;
}
