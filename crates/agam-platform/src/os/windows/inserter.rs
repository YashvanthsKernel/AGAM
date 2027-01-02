use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

use agam_core::{AppCategory, PasteOutcome, Result};
use tokio::sync::broadcast;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_INSERT, VK_SHIFT, VK_V,
};

use crate::os::windows::{INJECTED_EXTRA_INFO, clipboard, context};
use crate::{InsertStrategy, Inserter, InsertionEvent};

/// Process-wide channel publishing real insertion outcomes with foreground target process info.
static INSERTION_TX: OnceLock<broadcast::Sender<InsertionEvent>> = OnceLock::new();

fn insertion_channel() -> &'static broadcast::Sender<InsertionEvent> {
    INSERTION_TX.get_or_init(|| {
        let (tx, _) = broadcast::channel(32);
        tx
    })
}

fn emit_insertion(outcome: &PasteOutcome, target_process: Option<String>, target_pid: Option<u32>) {
    let tx = insertion_channel();
    if tx.receiver_count() == 0 {
        return;
    }
    let _ = tx.send(InsertionEvent {
        outcome: outcome.clone(),
        target_process,
        target_pid,
    });
}

/// Delay after injecting paste keystrokes before restoring the user's previous clipboard.
const PASTE_RESTORE_DELAY: Duration = Duration::from_millis(150);

/// Windows text insertion service using multi-format clipboard snapshot + `SendInput`
/// (`Ctrl+V`, or `Shift+Insert` for terminals) with `KEYEVENTF_UNICODE` typing fallback.
pub struct WindowsInserter;

impl WindowsInserter {
    pub fn new() -> Self {
        Self
    }

    fn detect_terminal_active() -> bool {
        context::query_active_context()
            .map(|ctx| ctx.category == AppCategory::Terminal)
            .unwrap_or(false)
    }

    fn send_inputs(inputs: &[INPUT]) -> Result<()> {
        if inputs.is_empty() {
            return Ok(());
        }
        let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent != inputs.len() as u32 {
            return Err(agam_core::AgamError::Platform(format!(
                "SendInput sent {sent}/{} events",
                inputs.len()
            )));
        }
        Ok(())
    }

    fn insert_via_clipboard(
        &self,
        text: &str,
        use_shift_insert: bool,
        expected_window_id: Option<u64>,
    ) -> Result<PasteOutcome> {
        let snapshot = clipboard::snapshot_clipboard().ok();
        let seq_after_set = clipboard::set_unicode_text(text)?;

        // Guard against pasting into a different window if focus shifted mid-transcription.
        if let Some(expected) = expected_window_id {
            let current = context::active_foreground_window_id();
            if current != Some(expected) {
                return Ok(PasteOutcome::ClipboardOnly {
                    reason: "active window changed before paste".into(),
                });
            }
        }

        let inputs = build_paste_inputs(use_shift_insert);
        let send_res = Self::send_inputs(&inputs);

        if send_res.is_ok() {
            // Give the target app time to process the paste command before restoring clipboard.
            thread::sleep(PASTE_RESTORE_DELAY);
        }

        if let Some(snap) = snapshot {
            match clipboard::restore_snapshot_if_unchanged(&snap, seq_after_set) {
                Ok(true) => {}
                Ok(false) => {
                    tracing::info!("clipboard changed externally during paste; skipping restore");
                }
                Err(e) => {
                    tracing::warn!(error = %e, "failed to restore previous clipboard snapshot");
                }
            }
        }

        match send_res {
            Ok(()) => Ok(PasteOutcome::Pasted),
            Err(e) => Ok(PasteOutcome::ClipboardOnly {
                reason: format!("paste keystroke failed: {e}"),
            }),
        }
    }

    fn insert_via_unicode_typing(&self, text: &str) -> Result<PasteOutcome> {
        let inputs = build_unicode_inputs(text);
        // Send in modest chunks to avoid overflowing the target window's input queue.
        for chunk in inputs.chunks(64) {
            Self::send_inputs(chunk)?;
        }
        Ok(PasteOutcome::Typed)
    }
}

impl Default for WindowsInserter {
    fn default() -> Self {
        Self::new()
    }
}

impl Inserter for WindowsInserter {
    fn insert(&self, text: &str, strategy: InsertStrategy) -> Result<PasteOutcome> {
        self.insert_for_window(text, strategy, None)
    }

    fn insert_for_window(
        &self,
        text: &str,
        strategy: InsertStrategy,
        expected_window_id: Option<u64>,
    ) -> Result<PasteOutcome> {
        if text.is_empty() {
            return Ok(PasteOutcome::Pasted);
        }

        let (target_process, target_pid) = context::active_foreground_process();

        let result = match strategy {
            InsertStrategy::ClipboardOnly => {
                let _ = clipboard::set_unicode_text(text)?;
                Ok(PasteOutcome::ClipboardOnly {
                    reason: "clipboard_only strategy requested".into(),
                })
            }
            InsertStrategy::KeystrokeTyping => {
                if let Some(expected) = expected_window_id
                    && context::active_foreground_window_id() != Some(expected)
                {
                    let _ = clipboard::set_unicode_text(text)?;
                    return Ok(PasteOutcome::ClipboardOnly {
                        reason: "active window changed before typing".into(),
                    });
                }
                self.insert_via_unicode_typing(text)
            }
            InsertStrategy::ClipboardPaste => {
                let is_terminal = Self::detect_terminal_active();
                self.insert_via_clipboard(text, is_terminal, expected_window_id)
            }
            InsertStrategy::Auto => {
                let is_terminal = Self::detect_terminal_active();
                match self.insert_via_clipboard(text, is_terminal, expected_window_id) {
                    Ok(PasteOutcome::Pasted) => Ok(PasteOutcome::Pasted),
                    Ok(PasteOutcome::ClipboardOnly { reason }) => {
                        if reason.contains("active window changed") {
                            return Ok(PasteOutcome::ClipboardOnly { reason });
                        }
                        tracing::debug!(reason = %reason, "falling back to unicode typing");
                        match self.insert_via_unicode_typing(text) {
                            Ok(outcome) => Ok(outcome),
                            Err(_) => Ok(PasteOutcome::ClipboardOnly { reason }),
                        }
                    }
                    Ok(other) => Ok(other),
                    Err(e) => {
                        tracing::debug!(error = %e, "clipboard insert failed; falling back to unicode typing");
                        match self.insert_via_unicode_typing(text) {
                            Ok(outcome) => Ok(outcome),
                            Err(te) => Ok(PasteOutcome::Failed(format!(
                                "clipboard: {e}; typing: {te}"
                            ))),
                        }
                    }
                }
            }
        };

        if let Ok(ref outcome) = result {
            emit_insertion(outcome, target_process, target_pid);
        }
        result
    }

    fn subscribe_insertions(&self) -> Option<broadcast::Receiver<InsertionEvent>> {
        Some(insertion_channel().subscribe())
    }
}

fn make_vk_input(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if key_up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: INJECTED_EXTRA_INFO,
            },
        },
    }
}

/// Build `SendInput` packets for either `Ctrl+V` (standard apps) or `Shift+Insert` (terminals).
pub fn build_paste_inputs(use_shift_insert: bool) -> [INPUT; 4] {
    if use_shift_insert {
        [
            make_vk_input(VK_SHIFT, false),
            make_vk_input(VK_INSERT, false),
            make_vk_input(VK_INSERT, true),
            make_vk_input(VK_SHIFT, true),
        ]
    } else {
        [
            make_vk_input(VK_CONTROL, false),
            make_vk_input(VK_V, false),
            make_vk_input(VK_V, true),
            make_vk_input(VK_CONTROL, true),
        ]
    }
}

/// Build `SendInput` packets using `KEYEVENTF_UNICODE` UTF-16 code units (supports emoji/surrogates).
pub fn build_unicode_inputs(text: &str) -> Vec<INPUT> {
    let mut out = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        out.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE,
                    time: 0,
                    dwExtraInfo: INJECTED_EXTRA_INFO,
                },
            },
        });
        out.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: INJECTED_EXTRA_INFO,
                },
            },
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_input_layout_ctrl_v() {
        let inputs = build_paste_inputs(false);
        assert_eq!(inputs.len(), 4);
        unsafe {
            assert_eq!(inputs[0].Anonymous.ki.wVk, VK_CONTROL);
            assert_eq!(inputs[0].Anonymous.ki.dwFlags, KEYBD_EVENT_FLAGS(0));
            assert_eq!(inputs[1].Anonymous.ki.wVk, VK_V);
            assert_eq!(inputs[2].Anonymous.ki.wVk, VK_V);
            assert_eq!(inputs[2].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
            assert_eq!(inputs[3].Anonymous.ki.wVk, VK_CONTROL);
            assert_eq!(inputs[3].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
            for input in inputs {
                assert_eq!(input.r#type, INPUT_KEYBOARD);
                assert_eq!(input.Anonymous.ki.dwExtraInfo, INJECTED_EXTRA_INFO);
            }
        }
    }

    #[test]
    fn paste_input_layout_shift_insert_for_terminals() {
        let inputs = build_paste_inputs(true);
        unsafe {
            assert_eq!(inputs[0].Anonymous.ki.wVk, VK_SHIFT);
            assert_eq!(inputs[1].Anonymous.ki.wVk, VK_INSERT);
            assert_eq!(inputs[2].Anonymous.ki.wVk, VK_INSERT);
            assert_eq!(inputs[3].Anonymous.ki.wVk, VK_SHIFT);
        }
    }

    #[test]
    fn unicode_input_layout_handles_surrogate_pairs() {
        // "A🎙" -> 'A' (1 UTF-16 unit) + '🎙' (2 UTF-16 surrogate units) = 3 * 2 events.
        let inputs = build_unicode_inputs("A\u{1F399}");
        assert_eq!(inputs.len(), 6);
        unsafe {
            assert_eq!(inputs[0].Anonymous.ki.wScan, b'A' as u16);
            assert_eq!(inputs[0].Anonymous.ki.dwFlags, KEYEVENTF_UNICODE);
            assert_eq!(
                inputs[1].Anonymous.ki.dwFlags,
                KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
            );
            assert_eq!(inputs[2].Anonymous.ki.dwExtraInfo, INJECTED_EXTRA_INFO);
        }
    }
}
