use agam_core::{AgamError, AppContext, Result, TextBoxInfo};

use crate::ContextService;

/// macOS `ContextService` designed around `NSWorkspace.sharedWorkspace.frontmostApplication`
/// and Accessibility (`AXUIElementCreateSystemWide` -> `kAXFocusedUIElementAttribute`,
/// `kAXSelectedTextAttribute`, `kAXValueAttribute`).
pub struct MacOsContextService;

impl MacOsContextService {
    pub fn new() -> Self {
        Self
    }
}

impl Default for MacOsContextService {
    fn default() -> Self {
        Self::new()
    }
}

impl ContextService for MacOsContextService {
    fn active_context(&self) -> Result<AppContext> {
        // TODO(macOS-runner): Query NSWorkspace frontmostApplication bundle/localizedName/path
        // and classify via `crate::app_classifier::classify_app`.
        Ok(AppContext::default())
    }

    fn focused_textbox(&self) -> Result<TextBoxInfo> {
        if !super::permissions::is_accessibility_trusted() {
            return Err(AgamError::PermissionDenied(
                "macOS Accessibility permission required for AXUIElement inspection".into(),
            ));
        }
        Ok(TextBoxInfo {
            app_context: self.active_context()?,
            ..Default::default()
        })
    }
}
