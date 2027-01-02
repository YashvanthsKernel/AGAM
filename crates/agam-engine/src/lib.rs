pub mod actor;
pub mod builder;
pub mod pipeline;

pub use actor::{AgamEngine, spawn_engine_actor};
pub use builder::{
    EngineBuilder, EngineDescriptor, EngineOptions, UnavailableSpeechEngine, available_asr_engines,
    available_llm_engines, default_asr_registry, default_asr_registry_with_models_dir,
    default_llm_registry, spawn_engine,
};

use agam_core::{AgamEvent, Config, DictationMode, DictationState, Result};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc, oneshot};

/// Commands sent from UI, tray, CLI, or hotkey services into the engine orchestrator.
#[derive(Debug)]
pub enum EngineCommand {
    StartCapture {
        mode: DictationMode,
    },
    StopCapture,
    Cancel,
    ToggleHandsFree,
    ReloadConfig(Box<Config>),
    SwitchAsrBackend {
        id: String,
    },
    SwitchLlmBackend {
        id: String,
    },
    PasteLast,
    UndoPolish,
    SetPaused(bool),
    StartMeeting {
        title: Option<String>,
    },
    StopMeeting,
    GetStatus(oneshot::Sender<EngineStatus>),
    RefreshModels,
    RerunHistory {
        id: String,
        asr_id: Option<String>,
        llm_id: Option<String>,
    },
    Shutdown,
}

/// Snapshot of the engine's current runtime status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineStatus {
    pub state: DictationState,
    pub mode: DictationMode,
    pub active_asr: String,
    pub active_llm: String,
    pub recording_meeting: bool,
    pub asr_available: bool,
    pub active_asr_streaming: bool,
}

/// Cloneable handle used by frontends to send commands and subscribe to engine events.
#[derive(Clone)]
pub struct EngineHandle {
    cmd_tx: mpsc::Sender<EngineCommand>,
    event_tx: broadcast::Sender<AgamEvent>,
}

impl EngineHandle {
    pub fn new(
        cmd_tx: mpsc::Sender<EngineCommand>,
        event_tx: broadcast::Sender<AgamEvent>,
    ) -> Self {
        Self { cmd_tx, event_tx }
    }

    pub async fn send(&self, cmd: EngineCommand) -> Result<()> {
        self.cmd_tx
            .send(cmd)
            .await
            .map_err(|_| agam_core::AgamError::InvalidState("engine channel closed".into()))
    }

    pub fn try_send(&self, cmd: EngineCommand) -> Result<()> {
        self.cmd_tx.try_send(cmd).map_err(|e| {
            agam_core::AgamError::InvalidState(format!("engine channel send failed: {e}"))
        })
    }

    pub async fn status(&self) -> Result<EngineStatus> {
        let (tx, rx) = oneshot::channel();
        self.send(EngineCommand::GetStatus(tx)).await?;
        rx.await
            .map_err(|_| agam_core::AgamError::InvalidState("engine dropped status reply".into()))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AgamEvent> {
        self.event_tx.subscribe()
    }
}
