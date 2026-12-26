pub mod autostart;
pub mod context;
pub mod hotkey;
pub mod inserter;
pub mod keychain;
pub mod mic_activity;
pub mod permissions;
pub mod single_instance;

use agam_core::Result;

use crate::{
    AutostartService, ContextService, HotkeyService, Inserter, KeychainStore, MicActivityMonitor,
    Permissions, Platform,
};

/// Active Linux display session type detected at runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinuxSession {
    X11,
    Wayland,
    Unknown,
}

impl LinuxSession {
    /// Detect the display server session from `XDG_SESSION_TYPE` / `WAYLAND_DISPLAY` / `DISPLAY`.
    pub fn detect() -> Self {
        if let Ok(kind) = std::env::var("XDG_SESSION_TYPE") {
            match kind.trim().to_ascii_lowercase().as_str() {
                "wayland" => return Self::Wayland,
                "x11" => return Self::X11,
                _ => {}
            }
        }
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return Self::Wayland;
        }
        if std::env::var_os("DISPLAY").is_some() {
            return Self::X11;
        }
        Self::Unknown
    }
}

/// Linux implementation of the `Platform` service bundle.
pub struct LinuxPlatform {
    session: LinuxSession,
    hotkeys: hotkey::LinuxHotkeyService,
    context: context::LinuxContextService,
    inserter: inserter::LinuxInserter,
    mic_monitor: mic_activity::LinuxMicActivityMonitor,
    keychain: keychain::LinuxKeychainStore,
    autostart: autostart::LinuxAutostartService,
}

impl LinuxPlatform {
    pub fn new() -> Result<Self> {
        let session = LinuxSession::detect();
        Ok(Self {
            session,
            hotkeys: hotkey::LinuxHotkeyService::new(session),
            context: context::LinuxContextService::new(),
            inserter: inserter::LinuxInserter::new(session),
            mic_monitor: mic_activity::LinuxMicActivityMonitor::new(),
            keychain: keychain::LinuxKeychainStore::new(),
            autostart: autostart::LinuxAutostartService::new()?,
        })
    }

    pub fn session(&self) -> LinuxSession {
        self.session
    }
}

impl Platform for LinuxPlatform {
    fn permissions(&self) -> Result<Permissions> {
        permissions::query_permissions(self.session)
    }

    fn hotkeys(&self) -> &dyn HotkeyService {
        &self.hotkeys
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
}
