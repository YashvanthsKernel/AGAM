use agam_core::{AppContext, Result, TextBoxInfo};

use crate::ContextService;

/// Linux `ContextService` designed around AT-SPI2 (`atspi` crate) for focused application,
/// window title, editability, selection, and caret context across X11 and Wayland.
pub struct LinuxContextService;

impl LinuxContextService {
    pub fn new() -> Self {
        Self
    }
}

impl Default for LinuxContextService {
    fn default() -> Self {
        Self::new()
    }
}

impl ContextService for LinuxContextService {
    fn active_context(&self) -> Result<AppContext> {
        // TODO(linux-runner): Query active top-level window via AT-SPI2 / X11 _NET_ACTIVE_WINDOW
        // and classify via `crate::app_classifier::classify_app`.
        Ok(AppContext::default())
    }

    fn focused_textbox(&self) -> Result<TextBoxInfo> {
        // TODO(linux-runner): Query focused AT-SPI2 Text/EditableText interfaces.
        Ok(TextBoxInfo {
            app_context: self.active_context()?,
            ..Default::default()
        })
    }
}
