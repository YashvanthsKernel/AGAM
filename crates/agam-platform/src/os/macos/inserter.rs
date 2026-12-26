use agam_core::{AgamError, PasteOutcome, Result};

use crate::{InsertStrategy, Inserter};

/// macOS text insertion service designed around `NSPasteboard` snapshot/restore + `CGEvent`
/// `Cmd+V` (`kVK_ANSI_V` with `kCGEventFlagMaskCommand`) and Unicode `CGEventKeyboardSetUnicodeString`
/// typing fallback.
pub struct MacOsInserter;

impl MacOsInserter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for MacOsInserter {
    fn default() -> Self {
        Self::new()
    }
}

impl Inserter for MacOsInserter {
    fn insert(&self, _text: &str, strategy: InsertStrategy) -> Result<PasteOutcome> {
        if matches!(strategy, InsertStrategy::ClipboardOnly) {
            return Err(AgamError::NotSupported(
                "macOS NSPasteboard inserter not yet verified on macOS hardware".into(),
            ));
        }
        if !super::permissions::is_accessibility_trusted() {
            return Err(AgamError::PermissionDenied(
                "macOS Accessibility permission required for CGEvent text insertion".into(),
            ));
        }
        Err(AgamError::NotSupported(
            "macOS NSPasteboard/CGEvent inserter not yet verified on macOS hardware".into(),
        ))
    }
}
