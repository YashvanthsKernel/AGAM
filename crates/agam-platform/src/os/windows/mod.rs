pub mod autostart;
pub mod clipboard;
pub mod context;
pub mod hotkey;
pub mod inserter;
pub mod keychain;
pub mod lifecycle;
pub mod mic_activity;
pub mod permissions;
pub mod single_instance;

use std::sync::Arc;

use agam_core::Result;

use crate::{
    AutostartService, ContextService, HotkeyService, Inserter, KeychainStore, MicActivityMonitor,
    Permissions, Platform,
};

/// Marker stored in `KEYBDINPUT::dwExtraInfo` / `KBDLLHOOKSTRUCT::dwExtraInfo` so our own
/// low-level keyboard hook ignores synthetic keystrokes sent by Agam (paste, unicode typing,
/// Start-menu suppression dummy key).
pub const INJECTED_EXTRA_INFO: usize = 0x4147_414D_0001; // "AGAM\0\x01"

/// Windows implementation of the `Platform` service bundle.
pub struct WindowsPlatform {
    hotkeys: Arc<hotkey::WindowsHotkeyService>,
    context: context::WindowsContextService,
    inserter: inserter::WindowsInserter,
    mic_monitor: mic_activity::WindowsMicActivityMonitor,
    keychain: keychain::WindowsKeychainStore,
    autostart: autostart::WindowsAutostartService,
}

impl WindowsPlatform {
    pub fn new() -> Result<Self> {
        Ok(Self {
            hotkeys: Arc::new(hotkey::WindowsHotkeyService::new()?),
            context: context::WindowsContextService::new(),
            inserter: inserter::WindowsInserter::new(),
            mic_monitor: mic_activity::WindowsMicActivityMonitor::new(),
            keychain: keychain::WindowsKeychainStore::new(),
            autostart: autostart::WindowsAutostartService::new()?,
        })
    }

    /// Expose the concrete hotkey service (e.g. for `set_cancel_active`).
    pub fn windows_hotkeys(&self) -> &hotkey::WindowsHotkeyService {
        self.hotkeys.as_ref()
    }
}

impl Platform for WindowsPlatform {
    fn permissions(&self) -> Result<Permissions> {
        permissions::query_permissions()
    }

    fn hotkeys(&self) -> &dyn HotkeyService {
        self.hotkeys.as_ref()
    }

    fn context(&self) -> &dyn ContextService {
        &self.context
    }

    fn inserter(&self) -> &dyn Inserter {
        &self.inserter
    }

    fn mic_monitor(&self) -> &dyn MicActivityMonitor {
        &self.mic_monitor
    }

    fn keychain(&self) -> &dyn KeychainStore {
        &self.keychain
    }

    fn autostart(&self) -> &dyn AutostartService {
        &self.autostart
    }

    fn reset_hotkeys_and_rearm(&self) {
        if let Err(e) = self.hotkeys.reset_and_rearm() {
            tracing::warn!(error = %e, "failed to reset and re-arm Windows hotkey hook");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SingleInstanceGuard, create_platform};

    #[test]
    fn windows_platform_construction_and_smoke() {
        let platform = WindowsPlatform::new().expect("WindowsPlatform::new should succeed");
        let perms = platform
            .permissions()
            .expect("permissions probe should succeed");
        assert_eq!(perms.accessibility, crate::PermissionStatus::NotRequired);

        // Headless sessions may have no foreground window or capture device; both must succeed gracefully.
        let _ctx = platform
            .context()
            .active_context()
            .expect("active_context should not fail");
        let _mics = platform
            .mic_monitor()
            .active_mic_apps()
            .expect("active_mic_apps should not fail");

        let boxed = create_platform().expect("create_platform should succeed");
        let _ = boxed.permissions().expect("boxed permissions");
    }

    #[test]
    fn windows_single_instance_guard_enforces_exclusivity() {
        let name = format!("agam-platform-test-{}", std::process::id());
        let first =
            single_instance::WindowsSingleInstanceGuard::acquire(&name).expect("first guard");
        assert!(first.is_primary());

        let second =
            single_instance::WindowsSingleInstanceGuard::acquire(&name).expect("second guard");
        assert!(!second.is_primary());

        drop(second);
        drop(first);

        let third = single_instance::WindowsSingleInstanceGuard::acquire(&name)
            .expect("third guard after drop");
        assert!(third.is_primary());
    }
}
