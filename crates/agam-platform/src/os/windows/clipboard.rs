use std::thread;
use std::time::Duration;

use agam_core::{AgamError, Result};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardSequenceNumber, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};

/// Standard Win32 `CF_UNICODETEXT` clipboard format ID.
pub const CF_UNICODETEXT: u32 = 13;

/// Total memory budget across all snapshotted clipboard formats (prevents RAM spikes on huge images).
pub const MAX_SNAPSHOT_TOTAL_BYTES: usize = 64 * 1024 * 1024;

/// Return the OS-maintained monotonic clipboard sequence number.
/// Incremented every time any process modifies clipboard contents.
pub fn clipboard_sequence_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// Pure helper determining whether restoring a snapshot would overwrite a newer clipboard change.
pub fn should_restore_clipboard(expected_seq_after_set: u32, current_seq: u32) -> bool {
    expected_seq_after_set != 0 && expected_seq_after_set == current_seq
}

/// Standard memory-backed clipboard formats that can be safely copied via `GlobalLock`/`GlobalSize`.
/// GDI/owner-drawn handles (bitmaps, palettes, metafiles, owner-display) are skipped safely.
pub fn is_copyable_clipboard_format(format: u32) -> bool {
    const CF_TEXT: u32 = 1;
    const CF_OEMTEXT: u32 = 7;
    const CF_DIB: u32 = 8;
    const CF_DIBV5: u32 = 17;
    const CF_LOCALE: u32 = 16;

    // Registered custom formats (HTML Format, Rich Text Format, Chromium/VSCode metadata, etc.)
    // are always in [0xC000, 0xFFFF] and are HGLOBAL memory-backed.
    matches!(
        format,
        CF_TEXT | CF_OEMTEXT | CF_DIB | CF_UNICODETEXT | CF_LOCALE | CF_DIBV5 | 0xC000..=0xFFFF
    )
}

/// Captured raw bytes for a single clipboard format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardFormatEntry {
    pub format: u32,
    pub bytes: Vec<u8>,
}

/// Multi-format snapshot of the Win32 clipboard captured before text insertion.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipboardSnapshot {
    pub entries: Vec<ClipboardFormatEntry>,
}

impl ClipboardSnapshot {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn format_ids(&self) -> Vec<u32> {
        self.entries.iter().map(|e| e.format).collect()
    }

    /// Encode UTF-16 null-terminated bytes suitable for `CF_UNICODETEXT`.
    pub fn encode_unicode_text(text: &str) -> Vec<u8> {
        let mut units: Vec<u16> = text.encode_utf16().collect();
        units.push(0);
        let mut bytes = Vec::with_capacity(units.len() * 2);
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    /// Decode UTF-16 null-terminated `CF_UNICODETEXT` bytes back into a Rust `String`.
    pub fn decode_unicode_text(bytes: &[u8]) -> Option<String> {
        if !bytes.len().is_multiple_of(2) {
            return None;
        }
        let mut units = Vec::with_capacity(bytes.len() / 2);
        for chunk in bytes.as_chunks::<2>().0 {
            let u = u16::from_le_bytes(*chunk);
            if u == 0 {
                break;
            }
            units.push(u);
        }
        Some(String::from_utf16_lossy(&units))
    }
}

/// RAII guard that guarantees `CloseClipboard()` is called as soon as it goes out of scope.
struct ClipboardGuard;

impl ClipboardGuard {
    fn open_with_retry(attempts: usize, delay: Duration) -> Result<Self> {
        let mut last_err = None;
        for attempt in 0..attempts {
            let res = unsafe { OpenClipboard(Some(HWND::default())) };
            match res {
                Ok(()) => return Ok(Self),
                Err(e) => {
                    last_err = Some(e);
                    if attempt + 1 < attempts {
                        thread::sleep(delay);
                    }
                }
            }
        }
        Err(AgamError::Platform(format!(
            "OpenClipboard failed after {attempts} attempts: {:?}",
            last_err
        )))
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Snapshot all copyable memory-backed formats currently in the Win32 clipboard.
/// Closes the clipboard before returning (never holds it open across awaits).
pub fn snapshot_clipboard() -> Result<ClipboardSnapshot> {
    let _guard = ClipboardGuard::open_with_retry(10, Duration::from_millis(12))?;
    let mut entries = Vec::new();
    let mut total_bytes: usize = 0;
    let mut fmt = 0u32;

    unsafe {
        loop {
            fmt = EnumClipboardFormats(fmt);
            if fmt == 0 {
                break;
            }
            if !is_copyable_clipboard_format(fmt) {
                continue;
            }
            let Ok(handle) = GetClipboardData(fmt) else {
                continue;
            };
            if handle.is_invalid() || handle.0.is_null() {
                continue;
            }
            let hglobal = HGLOBAL(handle.0);
            let size = GlobalSize(hglobal);
            if size == 0 || total_bytes.saturating_add(size) > MAX_SNAPSHOT_TOTAL_BYTES {
                // Enforce a hard total budget across all formats so huge images never spike RAM.
                tracing::debug!(
                    format = fmt,
                    size,
                    total_bytes,
                    "skipping clipboard format exceeding total snapshot cap"
                );
                continue;
            }
            let ptr = GlobalLock(hglobal);
            if ptr.is_null() {
                continue;
            }
            let bytes = std::slice::from_raw_parts(ptr as *const u8, size).to_vec();
            let _ = GlobalUnlock(hglobal);
            total_bytes = total_bytes.saturating_add(size);
            entries.push(ClipboardFormatEntry { format: fmt, bytes });
        }
    }

    Ok(ClipboardSnapshot { entries })
}

/// Replace clipboard contents with UTF-16 `CF_UNICODETEXT`, returning the resulting
/// Win32 clipboard sequence number so callers can detect concurrent external writes.
pub fn set_unicode_text(text: &str) -> Result<u32> {
    let bytes = ClipboardSnapshot::encode_unicode_text(text);
    let _guard = ClipboardGuard::open_with_retry(10, Duration::from_millis(12))?;

    unsafe {
        EmptyClipboard().map_err(|e| AgamError::Platform(format!("EmptyClipboard failed: {e}")))?;
        write_global_format(CF_UNICODETEXT, &bytes)?;
    }

    Ok(clipboard_sequence_number())
}

/// Restore a previously captured multi-format clipboard snapshot only if the clipboard
/// sequence number still matches `expected_seq_after_set`. Returns `Ok(true)` if restored,
/// or `Ok(false)` if an external copy occurred during the paste window (left untouched).
pub fn restore_snapshot_if_unchanged(
    snapshot: &ClipboardSnapshot,
    expected_seq_after_set: u32,
) -> Result<bool> {
    let current = clipboard_sequence_number();
    if !should_restore_clipboard(expected_seq_after_set, current) {
        tracing::debug!(
            expected = expected_seq_after_set,
            current,
            "skipping clipboard restore because clipboard changed externally"
        );
        return Ok(false);
    }
    let _guard = ClipboardGuard::open_with_retry(10, Duration::from_millis(12))?;
    // Re-check after acquiring clipboard lock to close the TOCTOU window.
    let locked_seq = clipboard_sequence_number();
    if !should_restore_clipboard(expected_seq_after_set, locked_seq) {
        return Ok(false);
    }

    unsafe {
        EmptyClipboard()
            .map_err(|e| AgamError::Platform(format!("EmptyClipboard failed on restore: {e}")))?;
        for entry in &snapshot.entries {
            if let Err(err) = write_global_format(entry.format, &entry.bytes) {
                tracing::debug!(
                    format = entry.format,
                    error = %err,
                    "skipping clipboard format that failed to restore"
                );
            }
        }
    }

    Ok(true)
}

unsafe fn write_global_format(format: u32, bytes: &[u8]) -> Result<()> {
    let hglobal = unsafe {
        GlobalAlloc(GMEM_MOVEABLE, bytes.len())
            .map_err(|e| AgamError::Platform(format!("GlobalAlloc failed for fmt {format}: {e}")))?
    };
    let dst = unsafe { GlobalLock(hglobal) };
    if dst.is_null() {
        return Err(AgamError::Platform(format!(
            "GlobalLock failed for fmt {format}"
        )));
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst as *mut u8, bytes.len());
        let _ = GlobalUnlock(hglobal);
    }
    unsafe {
        SetClipboardData(format, Some(HANDLE(hglobal.0))).map_err(|e| {
            AgamError::Platform(format!("SetClipboardData failed for fmt {format}: {e}"))
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_text_encode_decode_roundtrip() {
        let samples = [
            "hello world",
            "café naïve — 日本語 🎙️",
            "line1\r\nline2",
            "",
        ];
        for s in samples {
            let encoded = ClipboardSnapshot::encode_unicode_text(s);
            assert!(encoded.len() >= 2);
            assert_eq!(&encoded[encoded.len() - 2..], &[0, 0]);
            let decoded = ClipboardSnapshot::decode_unicode_text(&encoded).expect("decode utf16");
            assert_eq!(decoded, s);
        }
    }

    #[test]
    fn copyable_format_filter_skips_gdi_and_owner_handles() {
        assert!(is_copyable_clipboard_format(1)); // CF_TEXT
        assert!(is_copyable_clipboard_format(13)); // CF_UNICODETEXT
        assert!(is_copyable_clipboard_format(8)); // CF_DIB
        assert!(is_copyable_clipboard_format(17)); // CF_DIBV5
        assert!(is_copyable_clipboard_format(0xC042)); // Registered format (e.g. HTML)

        assert!(!is_copyable_clipboard_format(2)); // CF_BITMAP (GDI handle)
        assert!(!is_copyable_clipboard_format(3)); // CF_METAFILEPICT
        assert!(!is_copyable_clipboard_format(9)); // CF_PALETTE
        assert!(!is_copyable_clipboard_format(14)); // CF_ENHMETAFILE
        assert!(!is_copyable_clipboard_format(0x0080)); // CF_OWNERDISPLAY
    }

    #[test]
    fn snapshot_metadata_helpers() {
        let snap = ClipboardSnapshot {
            entries: vec![
                ClipboardFormatEntry {
                    format: CF_UNICODETEXT,
                    bytes: ClipboardSnapshot::encode_unicode_text("hi"),
                },
                ClipboardFormatEntry {
                    format: 0xC001,
                    bytes: b"<b>hi</b>".to_vec(),
                },
            ],
        };
        assert!(!snap.is_empty());
        assert_eq!(snap.format_ids(), vec![CF_UNICODETEXT, 0xC001]);
    }

    #[test]
    fn sequence_guard_prevents_external_clipboard_overwrite() {
        assert!(should_restore_clipboard(42, 42));
        assert!(!should_restore_clipboard(42, 43));
        assert!(!should_restore_clipboard(0, 0));
    }
}
