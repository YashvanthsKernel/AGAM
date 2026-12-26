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

/// macOS implementation of the `Platform` service bundle.
pub struct MacOsPlatform {
    hotkeys: hotkey::MacOsHotkeyService,
    context: context::MacOsContextService,
    inserter: inserter::MacOsInserter,
    mic_monitor: mic_activity::MacOsMicActivityMonitor,
    keychain: keychain::MacOsKeychainStore,
    autostart: autostart::MacOsAutostartService,
}

impl MacOsPlatform {
    pub fn new() -> Result<Self> {
        Ok(Self {
            hotkeys: hotkey::MacOsHotkeyService::new(),
            context: context::MacOsContextService::new(),
            inserter: inserter::MacOsInserter::new(),
            mic_monitor: mic_activity::MacOsMicActivityMonitor::new(),
            keychain: keychain::MacOsKeychainStore::new(),
            autostart: autostart::MacOsAutostartService::new()?,
        })
    }
}

impl Platform for MacOsPlatform {
    fn permissions(&self) -> Result<Permissions> {
        permissions::query_permissions()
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
