use std::sync::Mutex;
use std::time::Duration;

use agam_core::{AgamError, Result};
use tokio::sync::mpsc;

use crate::hotkey_parse::{
    DEFAULT_DOUBLE_TAP_WINDOW_MS, DEFAULT_HOLD_THRESHOLD_MS, HotkeyStateMachine,
};
use crate::os::linux::LinuxSession;
use crate::{HotkeyBinding, HotkeyEvent, HotkeyService};

/// Linux global hotkey service dispatching based on runtime session type:
/// - **X11**: `x11rb` XInput2 / `GrabKey` listener thread
/// - **Wayland**: `ashpd` `GlobalShortcuts` portal with `/dev/input/event*` (`evdev`) fallback
///   for users in the `input` group when the compositor lacks portal support
pub struct LinuxHotkeyService {
    session: LinuxSession,
    machine: Mutex<HotkeyStateMachine>,
    subscribers: Mutex<Vec<mpsc::Sender<HotkeyEvent>>>,
}

impl LinuxHotkeyService {
    pub fn new(session: LinuxSession) -> Self {
        Self {
            session,
            machine: Mutex::new(HotkeyStateMachine::new(
                Duration::from_millis(DEFAULT_HOLD_THRESHOLD_MS),
                Duration::from_millis(DEFAULT_DOUBLE_TAP_WINDOW_MS),
            )),
            subscribers: Mutex::new(Vec::new()),
        }
    }

    pub fn session(&self) -> LinuxSession {
        self.session
    }
}

impl HotkeyService for LinuxHotkeyService {
    fn register(&self, bindings: &[HotkeyBinding]) -> Result<()> {
        let mut sm = self
            .machine
            .lock()
            .map_err(|_| AgamError::Platform("Linux hotkey lock poisoned".into()))?;
        sm.set_bindings(bindings)?;

        match self.session {
            LinuxSession::X11 => {
                // TODO(linux-runner): Spawn x11rb event loop grabbing parsed chords.
                Err(AgamError::NotSupported(
                    "Linux X11 x11rb hotkey backend not yet verified on Linux".into(),
                ))
            }
            LinuxSession::Wayland => {
                // TODO(linux-runner): Try ashpd GlobalShortcuts portal first; fall back to evdev.
                Err(AgamError::NotSupported(
                    "Linux Wayland ashpd/evdev hotkey backend not yet verified on Linux".into(),
                ))
            }
            LinuxSession::Unknown => Err(AgamError::NotSupported(
                "no X11 or Wayland display session detected".into(),
            )),
        }
    }

    fn unregister_all(&self) -> Result<()> {
        let mut sm = self
            .machine
            .lock()
            .map_err(|_| AgamError::Platform("Linux hotkey lock poisoned".into()))?;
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
