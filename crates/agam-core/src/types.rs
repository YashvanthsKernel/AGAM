use serde::{Deserialize, Serialize};

use crate::config::AppCategory;

/// Foreground application context captured when dictation begins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AppContext {
    pub app_name: String,
    pub exe_path: Option<String>,
    pub window_title: Option<String>,
    pub url: Option<String>,
    pub category: AppCategory,
}

/// Focused text box snapshot used for smart spacing, casing, and Polish mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TextBoxInfo {
    pub is_editable: bool,
    pub selected_text: Option<String>,
    pub text_before_caret: Option<String>,
    pub text_after_caret: Option<String>,
    pub app_context: AppContext,
}

/// Lifecycle state of the dictation orchestrator state machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
pub enum DictationState {
    #[default]
    Idle,
    Arming,
    Recording,
    Finalizing,
    Transcribing,
    PostProcessing,
    Refining,
    Inserting,
    Saved,
    Cancelled,
    Error(String),
}

impl DictationState {
    pub fn is_active(&self) -> bool {
        matches!(
            self,
            Self::Arming
                | Self::Recording
                | Self::Finalizing
                | Self::Transcribing
                | Self::PostProcessing
                | Self::Refining
                | Self::Inserting
        )
    }
}

/// Active interaction mode for a capture session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DictationMode {
    #[default]
    Dictation,
    Polish,
    Command,
    Scratchpad,
}

/// Result of attempting to insert processed text into the target application.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PasteOutcome {
    Pasted,
    Typed,
    ClipboardOnly { reason: String },
    Failed(String),
}

/// Detailed status code returned by Polish mode runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolishStatus {
    Succeeded,
    LongText,
    ShortText,
    Timeout,
    Error,
    Cancelled,
    NoChanges,
    NotEditable,
    NoText,
    NoInstructions,
}

/// Kind of swappable backend subsystem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendKind {
    Asr,
    Llm,
    Vad,
}

/// Events broadcast by the engine to UI, tray, CLI, and diagnostics subscribers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgamEvent {
    StateChanged {
        state: DictationState,
        mode: DictationMode,
    },
    AudioLevel(f32),
    Partial(String),
    Final {
        id: String,
        asr_text: String,
        cleaned_text: String,
        final_text: String,
        engine: String,
        llm_engine: String,
        lat_total_ms: u64,
    },
    Inserted {
        outcome: PasteOutcome,
    },
    Error {
        stage: String,
        message: String,
    },
    BackendSwitched {
        kind: BackendKind,
        id: String,
    },
    MeetingDetected {
        app: String,
    },
    DictionarySuggestion {
        phrase: String,
        replacement: String,
    },
    ModelDownloadProgress {
        model_id: String,
        downloaded: u64,
        total: Option<u64>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_activity_check() {
        assert!(!DictationState::Idle.is_active());
        assert!(DictationState::Recording.is_active());
        assert!(DictationState::Refining.is_active());
        assert!(!DictationState::Saved.is_active());
        assert!(!DictationState::Error("boom".into()).is_active());
    }

    #[test]
    fn event_json_roundtrip() {
        let ev = AgamEvent::Final {
            id: "01950000-0000-7000-8000-000000000001".into(),
            asr_text: "um hello world".into(),
            cleaned_text: "Hello world.".into(),
            final_text: "Hello world.".into(),
            engine: "sherpa-parakeet".into(),
            llm_engine: "rules".into(),
            lat_total_ms: 420,
        };
        let json = serde_json::to_string(&ev).expect("serialize");
        let back: AgamEvent = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(ev, back);
    }
}
