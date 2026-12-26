use std::sync::Mutex;
use std::time::Duration;

use agam_core::{AgamError, Result};
use tokio::sync::mpsc;

use crate::hotkey_parse::{
    DEFAULT_DOUBLE_TAP_WINDOW_MS, DEFAULT_HOLD_THRESHOLD_MS, HotkeyStateMachine,
};
use crate::{HotkeyBinding, HotkeyEvent, HotkeyService};

/// macOS global hotkey service designed around a `CGEventTap` (`kCGHIDEventTap`,
/// `kCGEventKeyDown`/`kCGEventKeyUp`/`kCGEventFlagsChanged`) attached to a dedicated
/// `CFRunLoop` thread, feeding events into the shared `HotkeyStateMachine`.
///
/// Requires Accessibility permission (`AXIsProcessTrusted() == true`) or Input Monitoring.
pub struct MacOsHotkeyService {
    machine: Mutex<HotkeyStateMachine>,
    subscribers: Mutex<Vec<mpsc::Sender<HotkeyEvent>>>,
}

impl MacOsHotkeyService {
    pub fn new() -> Self {
        Self {
            machine: Mutex::new(HotkeyStateMachine::new(
                Duration::from_millis(DEFAULT_HOLD_THRESHOLD_MS),
                Duration::from_millis(DEFAULT_DOUBLE_TAP_WINDOW_MS),
            )),
            subscribers: Mutex::new(Vec::new()),
        }
    }
}

impl Default for MacOsHotkeyService {
    fn default() -> Self {
        Self::new()
    }
}

impl HotkeyService for MacOsHotkeyService {
    fn register(&self, bindings: &[HotkeyBinding]) -> Result<()> {
        let mut sm = self
            .machine
            .lock()
            .map_err(|_| AgamError::Platform("macOS hotkey lock poisoned".into()))?;
        sm.set_bindings(bindings)?;

        // Check Accessibility permission before attempting CGEventTap creation.
        if !super::permissions::is_accessibility_trusted() {
            return Err(AgamError::PermissionDenied(
                "macOS Accessibility permission required for CGEventTap global hotkeys".into(),
            ));
        }

        // TODO(macOS-runner): Attach CGEventTapCreate(kCGHIDEventTap, kCGHeadInsertEventTap, ...)
        // on a dedicated CFRunLoop thread and forward key/flag transitions into `self.machine`.
        Err(AgamError::NotSupported(
            "macOS CGEventTap runtime loop not yet verified on macOS hardware".into(),
        ))
    }

    fn unregister_all(&self) -> Result<()> {
        let mut sm = self
            .machine
            .lock()
            .map_err(|_| AgamError::Platform("macOS hotkey lock poisoned".into()))?;
        sm.clear_bindings();
        Ok(())
    }

    fn subscribe(&self) -> mpsc::Receiver<HotkeyEvent> {
        let (tx, rx) = mpsc::channel(64);
        if let Ok(mut subs) = self.subscribers.lock() {
            subs.push(tx);
        }
        rx
    }
}
