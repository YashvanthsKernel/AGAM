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

/// Real physical key-down / key-up state event emitted by the global keyboard hook.
/// Used by Onboarding Step 4 to illuminate physical keycaps honestly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyStateEvent {
    /// Canonical keycap display label (e.g. `"Ctrl"`, `"Win"`, `"Alt"`, `"Shift"`, `"Caps Lock"`, `"Space"`, `"A"`).
    pub key_label: String,
    /// `true` on physical key-down, `false` on physical key-up.
    pub pressed: bool,
    /// Raw platform virtual-key code (e.g. Win32 `VK_*`) to distinguish left/right physical keys.
    pub vk_code: Option<u32>,
}

/// Result of a text-insertion attempt carrying the foreground target process identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InsertionEvent {
    /// Actual insertion outcome returned by the inserter.
    pub outcome: PasteOutcome,
    /// Executable filename of the foreground target process at injection time (e.g. `"notepad.exe"`).
    pub target_process: Option<String>,
    /// Process ID of the foreground target window at injection time, if known.
    pub target_pid: Option<u32>,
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

    /// Update the hold threshold (ms) used for modifier-only push-to-talk chords.
    fn set_hold_threshold_ms(&self, _hold_threshold_ms: u64) {}

    /// Subscribe to real physical key-down / key-up events for live keycap feedback.
    /// Returns `None` on platforms that do not expose raw physical key states.
    fn subscribe_key_states(&self) -> Option<tokio::sync::broadcast::Receiver<KeyStateEvent>> {
        None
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

    /// Subscribe to insertion-result events carrying the foreground target process name.
    /// Returns `None` when not supported by the platform inserter.
    fn subscribe_insertions(&self) -> Option<tokio::sync::broadcast::Receiver<InsertionEvent>> {
        None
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

/// System/window lifecycle events emitted by the OS broadcast listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifecycleEvent {
    ShowHub,
    ExplicitQuit,
    PowerSuspend,
    PowerResume,
    SessionLock,
    SessionUnlock,
    DisplayChanged,
}

#[cfg(target_os = "windows")]
pub use os::windows::lifecycle::{
    LIFECYCLE_CLASS_NAME, LifecycleHandle, attach_parent_console,
    signal_existing_instance_show_hub, start_lifecycle_listener,
};

#[cfg(not(target_os = "windows"))]
pub struct LifecycleHandle {
    tx: tokio::sync::broadcast::Sender<LifecycleEvent>,
}

#[cfg(not(target_os = "windows"))]
impl LifecycleHandle {
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<LifecycleEvent> {
        self.tx.subscribe()
    }

    pub fn stop(&mut self) {}
}

#[cfg(not(target_os = "windows"))]
pub fn start_lifecycle_listener() -> Result<LifecycleHandle> {
    let (tx, _) = tokio::sync::broadcast::channel(16);
    Ok(LifecycleHandle { tx })
}

#[cfg(not(target_os = "windows"))]
pub fn signal_existing_instance_show_hub() -> bool {
    false
}

#[cfg(not(target_os = "windows"))]
pub fn attach_parent_console() -> bool {
    false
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

    /// Clear stuck modifier/hotkey state and re-arm hooks (called after sleep/resume or lock/unlock).
    fn reset_hotkeys_and_rearm(&self) {}
}
