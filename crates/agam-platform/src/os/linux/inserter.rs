use std::thread;
use std::time::Duration;

use agam_core::{AgamError, PasteOutcome, Result};
use arboard::Clipboard;
use enigo::{Direction, Enigo, Key, Keyboard, Settings};

use crate::os::linux::LinuxSession;
use crate::{InsertStrategy, Inserter};

const PASTE_RESTORE_DELAY: Duration = Duration::from_millis(150);

/// Linux text insertion service using `arboard` for clipboard snapshot/set/restore and
/// `enigo` (X11) or `wtype`/`ydotool` (Wayland) for paste / typing synthesis.
pub struct LinuxInserter {
    session: LinuxSession,
}

impl LinuxInserter {
    pub fn new(session: LinuxSession) -> Self {
        Self { session }
    }

    fn insert_via_clipboard(&self, text: &str) -> Result<PasteOutcome> {
        let mut clipboard = Clipboard::new()
            .map_err(|e| AgamError::Platform(format!("clipboard init failed: {e}")))?;
        let previous = clipboard.get_text().ok();
        clipboard
            .set_text(text.to_string())
            .map_err(|e| AgamError::Platform(format!("clipboard set failed: {e}")))?;
        drop(clipboard);

        let paste_res = match self.session {
            LinuxSession::X11 => self.send_enigo_ctrl_v(),
            LinuxSession::Wayland => {
                // TODO(linux-runner): Invoke `wtype -M ctrl v -m ctrl` or `ydotool` socket.
                Err(AgamError::NotSupported(
                    "Wayland paste helper (wtype/ydotool) not yet wired".into(),
                ))
            }
            LinuxSession::Unknown => Err(AgamError::NotSupported(
                "no X11/Wayland session for paste".into(),
            )),
        };

        if paste_res.is_ok() {
            thread::sleep(PASTE_RESTORE_DELAY);
            if let Some(prev) = previous
                && let Ok(mut cb) = Clipboard::new()
            {
                let _ = cb.set_text(prev);
            }
            Ok(PasteOutcome::Pasted)
        } else {
            Ok(PasteOutcome::ClipboardOnly {
                reason: paste_res.err().map(|e| e.to_string()).unwrap_or_default(),
            })
        }
    }

    fn send_enigo_ctrl_v(&self) -> Result<()> {
        let mut enigo = Enigo::new(&Settings::default())
            .map_err(|e| AgamError::Platform(format!("enigo init failed: {e}")))?;
        enigo
            .key(Key::Control, Direction::Press)
            .map_err(|e| AgamError::Platform(format!("enigo ctrl down failed: {e}")))?;
        let v_res = enigo.key(Key::Unicode('v'), Direction::Click);
        let up_res = enigo.key(Key::Control, Direction::Release);
        v_res.map_err(|e| AgamError::Platform(format!("enigo 'v' failed: {e}")))?;
        up_res.map_err(|e| AgamError::Platform(format!("enigo ctrl up failed: {e}")))?;
        Ok(())
    }

    fn insert_via_typing(&self, text: &str) -> Result<PasteOutcome> {
        let mut enigo = Enigo::new(&Settings::default())
            .map_err(|e| AgamError::Platform(format!("enigo init failed: {e}")))?;
        enigo
            .text(text)
            .map_err(|e| AgamError::Platform(format!("enigo typing failed: {e}")))?;
        Ok(PasteOutcome::Typed)
    }
}

impl Inserter for LinuxInserter {
    fn insert(&self, text: &str, strategy: InsertStrategy) -> Result<PasteOutcome> {
        if text.is_empty() {
            return Ok(PasteOutcome::Pasted);
        }
        match strategy {
            InsertStrategy::ClipboardOnly => {
                let mut cb = Clipboard::new()
                    .map_err(|e| AgamError::Platform(format!("clipboard init failed: {e}")))?;
                cb.set_text(text.to_string())
                    .map_err(|e| AgamError::Platform(format!("clipboard set failed: {e}")))?;
                Ok(PasteOutcome::ClipboardOnly {
                    reason: "clipboard_only strategy requested".into(),
                })
            }
            InsertStrategy::KeystrokeTyping => self.insert_via_typing(text),
            InsertStrategy::ClipboardPaste | InsertStrategy::Auto => {
                self.insert_via_clipboard(text)
            }
        }
    }
}
