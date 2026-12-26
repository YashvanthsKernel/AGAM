use agam_core::{AgamEvent, Config, DictationMode, DictationState, Result};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc};

/// Commands sent from UI, tray, CLI, or hotkey services into the engine orchestrator.
#[derive(Debug, Clone)]
pub enum EngineCommand {
    StartCapture { mode: DictationMode },
    StopCapture,
    Cancel,
    ToggleHandsFree,
    ReloadConfig(Box<Config>),
    SwitchAsrBackend { id: String },
    SwitchLlmBackend { id: String },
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

    pub fn subscribe(&self) -> broadcast::Receiver<AgamEvent> {
        self.event_tx.subscribe()
    }
}
