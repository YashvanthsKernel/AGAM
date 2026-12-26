pub mod app_classifier;
pub mod hotkey_parse;
#[cfg(any(test, feature = "test-utils"))]
pub mod mock;
pub mod os;

use agam_core::{AppContext, PasteOutcome, Result, TextBoxInfo};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

pub use app_classifier::{classify_app, infer_app_name};
pub use hotkey_parse::{
    DEFAULT_DOUBLE_TAP_WINDOW_MS, DEFAULT_HOLD_THRESHOLD_MS, HotkeyDecision, HotkeyStateMachine,
    KeyCode, Modifiers, ParsedChord, parse_binding, parse_chord,
};
#[cfg(any(test, feature = "test-utils"))]
pub use mock::MockPlatform;
pub use os::create_platform;

/// Logical kind of global hotkey action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyKind {
    PushToTalk,
    HandsFree,
    Polish,
    Scratchpad,
    Cancel,
}

/// Parsed binding mapping an OS hotkey chord to a logical `HotkeyKind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyBinding {
    pub kind: HotkeyKind,
    pub accelerator: String,
    pub double_tap: bool,
}

/// Low-level hotkey transition emitted by `HotkeyService`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyEvent {
    Pressed(HotkeyKind),
    Released(HotkeyKind),
    DoubleTapped(HotkeyKind),
}

/// Strategy used to insert text into the active foreground application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum InsertStrategy {
    #[default]
    Auto,
    ClipboardPaste,
    KeystrokeTyping,
    ClipboardOnly,
}

/// Current state of an OS permission required by Agam.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionStatus {
    Granted,
    Denied,
    NotDetermined,
    NotRequired,
}

/// Snapshot of OS permissions needed across Windows, macOS, and Linux.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permissions {
    pub microphone: PermissionStatus,
    pub accessibility: PermissionStatus,
    pub screen_audio_capture: PermissionStatus,
}

/// Global hotkey listener service.
pub trait HotkeyService: Send + Sync {
    fn register(&self, bindings: &[HotkeyBinding]) -> Result<()>;
    fn unregister_all(&self) -> Result<()>;
    fn subscribe(&self) -> mpsc::Receiver<HotkeyEvent>;

    /// Inform the platform hook whether global `Escape` should be swallowed (only while dictating).
    fn set_cancel_active(&self, _active: bool) {}

    /// Return `true` when the platform hotkey state machine already waited `hold_threshold_ms`
    /// before emitting `HotkeyEvent::Pressed(PushToTalk)`, preventing double arming delays.
    fn hold_already_enforced(&self) -> bool {
        false
    }
}

/// Foreground app and focused text-box inspection service.
pub trait ContextService: Send + Sync {
    fn active_context(&self) -> Result<AppContext>;
    fn focused_textbox(&self) -> Result<TextBoxInfo>;

    /// Opaque OS handle of the current foreground window (e.g., Win32 `HWND` as `u64`).
    /// Used to guard against pasting into a different window if focus shifts mid-transcription.
    fn active_window_id(&self) -> Option<u64> {
        None
    }
}

/// Text insertion service (clipboard + paste, keystroke simulation, clipboard fallback).
pub trait Inserter: Send + Sync {
    fn insert(&self, text: &str, strategy: InsertStrategy) -> Result<PasteOutcome>;

    /// Insert text while verifying that the active foreground window still matches
    /// `expected_window_id` (when supplied). Implementations that cannot verify fall back to `insert`.
    fn insert_for_window(
        &self,
        text: &str,
        strategy: InsertStrategy,
        _expected_window_id: Option<u64>,
    ) -> Result<PasteOutcome> {
        self.insert(text, strategy)
    }
}

/// Monitors OS microphone usage by other apps to detect active meetings/calls.
pub trait MicActivityMonitor: Send + Sync {
    fn active_mic_apps(&self) -> Result<Vec<String>>;
}

/// OS credential store abstraction for API keys and secrets.
pub trait KeychainStore: Send + Sync {
    fn set_secret(&self, key: &str, value: &str) -> Result<()>;
    fn get_secret(&self, key: &str) -> Result<Option<String>>;
    fn delete_secret(&self, key: &str) -> Result<()>;
}

/// Launch-at-login registration service.
pub trait AutostartService: Send + Sync {
    fn is_enabled(&self) -> Result<bool>;
    fn set_enabled(&self, enabled: bool) -> Result<()>;
}

/// RAII guard preventing multiple concurrent Agam desktop instances.
pub trait SingleInstanceGuard: Send {
    fn is_primary(&self) -> bool;
}

/// Aggregate platform service bundle for the host OS.
pub trait Platform: Send + Sync {
    fn permissions(&self) -> Result<Permissions>;
    fn hotkeys(&self) -> &dyn HotkeyService;
    fn context(&self) -> &dyn ContextService;
    fn inserter(&self) -> &dyn Inserter;
    fn mic_monitor(&self) -> &dyn MicActivityMonitor;
    fn keychain(&self) -> &dyn KeychainStore;
    fn autostart(&self) -> &dyn AutostartService;
}
