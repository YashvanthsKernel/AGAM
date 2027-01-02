use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use agam_core::{AppContext, PasteOutcome, Result, TextBoxInfo};
use tokio::sync::mpsc;

use crate::{
    AutostartService, ContextService, HotkeyBinding, HotkeyEvent, HotkeyService, InsertStrategy,
    Inserter, InsertionEvent, KeyStateEvent, KeychainStore, MicActivityMonitor, PermissionStatus,
    Permissions, Platform, SingleInstanceGuard,
};

/// In-memory mock hotkey service for unit and integration tests.
pub struct MockHotkeyService {
    pub bindings: Mutex<Vec<HotkeyBinding>>,
    senders: Mutex<Vec<mpsc::Sender<HotkeyEvent>>>,
    key_state_tx: tokio::sync::broadcast::Sender<KeyStateEvent>,
}

impl Default for MockHotkeyService {
    fn default() -> Self {
        let (key_state_tx, _) = tokio::sync::broadcast::channel(64);
        Self {
            bindings: Mutex::new(Vec::new()),
            senders: Mutex::new(Vec::new()),
            key_state_tx,
        }
    }
}

impl MockHotkeyService {
    pub fn emit(&self, event: HotkeyEvent) {
        let mut senders = self.senders.lock().expect("mock hotkey lock");
        senders.retain(|tx| tx.try_send(event).is_ok());
    }

    pub fn emit_key_state(&self, event: KeyStateEvent) {
        let _ = self.key_state_tx.send(event);
    }

    pub fn registered_bindings(&self) -> Vec<HotkeyBinding> {
        self.bindings.lock().expect("mock hotkey lock").clone()
    }
}

impl HotkeyService for MockHotkeyService {
    fn register(&self, bindings: &[HotkeyBinding]) -> Result<()> {
        *self.bindings.lock().expect("mock hotkey lock") = bindings.to_vec();
        Ok(())
    }

    fn unregister_all(&self) -> Result<()> {
        self.bindings.lock().expect("mock hotkey lock").clear();
        Ok(())
    }

    fn subscribe(&self) -> mpsc::Receiver<HotkeyEvent> {
        let (tx, rx) = mpsc::channel(64);
        self.senders.lock().expect("mock hotkey lock").push(tx);
        rx
    }

    fn subscribe_key_states(&self) -> Option<tokio::sync::broadcast::Receiver<KeyStateEvent>> {
        Some(self.key_state_tx.subscribe())
    }
}

/// In-memory mock context service.
#[derive(Default)]
pub struct MockContextService {
    pub context: Mutex<AppContext>,
    pub textbox: Mutex<TextBoxInfo>,
}

impl MockContextService {
    pub fn set_context(&self, ctx: AppContext) {
        *self.context.lock().expect("mock context lock") = ctx;
    }

    pub fn set_textbox(&self, info: TextBoxInfo) {
        *self.textbox.lock().expect("mock textbox lock") = info;
    }
}

impl ContextService for MockContextService {
    fn active_context(&self) -> Result<AppContext> {
        Ok(self.context.lock().expect("mock context lock").clone())
    }

    fn focused_textbox(&self) -> Result<TextBoxInfo> {
        Ok(self.textbox.lock().expect("mock textbox lock").clone())
    }
}

/// In-memory mock inserter recording all inserted strings and strategies.
pub struct MockInserter {
    pub inserted: Mutex<Vec<(String, InsertStrategy)>>,
    pub outcome: Mutex<PasteOutcome>,
    pub target_process: Mutex<Option<String>>,
    pub target_pid: Mutex<Option<u32>>,
    insertion_tx: tokio::sync::broadcast::Sender<InsertionEvent>,
}

impl Default for MockInserter {
    fn default() -> Self {
        let (insertion_tx, _) = tokio::sync::broadcast::channel(32);
        Self {
            inserted: Mutex::new(Vec::new()),
            outcome: Mutex::new(PasteOutcome::Pasted),
            target_process: Mutex::new(Some("notepad.exe".to_string())),
            target_pid: Mutex::new(Some(9999)),
            insertion_tx,
        }
    }
}

impl MockInserter {
    pub fn take_inserted(&self) -> Vec<(String, InsertStrategy)> {
        std::mem::take(&mut *self.inserted.lock().expect("mock inserter lock"))
    }

    pub fn set_outcome(&self, outcome: PasteOutcome) {
        *self.outcome.lock().expect("mock inserter lock") = outcome;
    }

    pub fn set_target_process(&self, process: Option<String>, pid: Option<u32>) {
        *self.target_process.lock().expect("mock inserter lock") = process;
        *self.target_pid.lock().expect("mock inserter lock") = pid;
    }

    pub fn emit_insertion(&self, event: InsertionEvent) {
        let _ = self.insertion_tx.send(event);
    }
}

impl Inserter for MockInserter {
    fn insert(&self, text: &str, strategy: InsertStrategy) -> Result<PasteOutcome> {
        self.inserted
            .lock()
            .expect("mock inserter lock")
            .push((text.to_string(), strategy));
        let outcome = self.outcome.lock().expect("mock inserter lock").clone();
        let target_process = self
            .target_process
            .lock()
            .expect("mock inserter lock")
            .clone();
        let target_pid = *self.target_pid.lock().expect("mock inserter lock");
        let _ = self.insertion_tx.send(InsertionEvent {
            outcome: outcome.clone(),
            target_process,
            target_pid,
        });
        Ok(outcome)
    }

    fn subscribe_insertions(&self) -> Option<tokio::sync::broadcast::Receiver<InsertionEvent>> {
        Some(self.insertion_tx.subscribe())
    }
}

/// In-memory mock microphone activity monitor.
#[derive(Default)]
pub struct MockMicMonitor {
    pub active_apps: Mutex<Vec<String>>,
}

impl MockMicMonitor {
    pub fn set_active_apps(&self, apps: Vec<String>) {
        *self.active_apps.lock().expect("mock mic lock") = apps;
    }
}

impl MicActivityMonitor for MockMicMonitor {
    fn active_mic_apps(&self) -> Result<Vec<String>> {
        Ok(self.active_apps.lock().expect("mock mic lock").clone())
    }
}

/// In-memory mock keychain store.
#[derive(Default)]
pub struct MockKeychainStore {
    secrets: Mutex<HashMap<String, String>>,
}

impl KeychainStore for MockKeychainStore {
    fn set_secret(&self, key: &str, value: &str) -> Result<()> {
        self.secrets
            .lock()
            .expect("mock keychain lock")
            .insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .secrets
            .lock()
            .expect("mock keychain lock")
            .get(key)
            .cloned())
    }

    fn delete_secret(&self, key: &str) -> Result<()> {
        self.secrets.lock().expect("mock keychain lock").remove(key);
        Ok(())
    }
}

/// In-memory mock autostart service.
#[derive(Default)]
pub struct MockAutostartService {
    enabled: AtomicBool,
}

impl AutostartService for MockAutostartService {
    fn is_enabled(&self) -> Result<bool> {
        Ok(self.enabled.load(Ordering::SeqCst))
    }

    fn set_enabled(&self, enabled: bool) -> Result<()> {
        self.enabled.store(enabled, Ordering::SeqCst);
        Ok(())
    }
}

/// Mock single-instance guard.
pub struct MockSingleInstanceGuard {
    primary: bool,
}

impl MockSingleInstanceGuard {
    pub fn new(primary: bool) -> Self {
        Self { primary }
    }
}

impl SingleInstanceGuard for MockSingleInstanceGuard {
    fn is_primary(&self) -> bool {
        self.primary
    }
}

/// Reusable mock implementation of all `agam-platform` traits.
pub struct MockPlatform {
    pub permissions: Mutex<Permissions>,
    pub hotkeys: Arc<MockHotkeyService>,
    pub context: Arc<MockContextService>,
    pub inserter: Arc<MockInserter>,
    pub mic_monitor: Arc<MockMicMonitor>,
    pub keychain: Arc<MockKeychainStore>,
    pub autostart: Arc<MockAutostartService>,
}

impl Default for MockPlatform {
    fn default() -> Self {
        Self {
            permissions: Mutex::new(Permissions {
                microphone: PermissionStatus::Granted,
                accessibility: PermissionStatus::Granted,
                screen_audio_capture: PermissionStatus::Granted,
            }),
            hotkeys: Arc::new(MockHotkeyService::default()),
            context: Arc::new(MockContextService::default()),
            inserter: Arc::new(MockInserter::default()),
            mic_monitor: Arc::new(MockMicMonitor::default()),
            keychain: Arc::new(MockKeychainStore::default()),
            autostart: Arc::new(MockAutostartService::default()),
        }
    }
}

impl MockPlatform {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Platform for MockPlatform {
    fn permissions(&self) -> Result<Permissions> {
        Ok(self.permissions.lock().expect("mock perms lock").clone())
    }

    fn hotkeys(&self) -> &dyn HotkeyService {
        self.hotkeys.as_ref()
    }

    fn context(&self) -> &dyn ContextService {
        self.context.as_ref()
    }

    fn inserter(&self) -> &dyn Inserter {
        self.inserter.as_ref()
    }

    fn mic_monitor(&self) -> &dyn MicActivityMonitor {
        self.mic_monitor.as_ref()
    }

    fn keychain(&self) -> &dyn KeychainStore {
        self.keychain.as_ref()
    }

    fn autostart(&self) -> &dyn AutostartService {
        self.autostart.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HotkeyKind;

    #[test]
    fn mock_platform_records_operations() {
        let mock = MockPlatform::new();
        assert_eq!(
            mock.permissions().unwrap().microphone,
            PermissionStatus::Granted
        );

        let mut rx = mock.hotkeys().subscribe();
        mock.hotkeys
            .emit(HotkeyEvent::Pressed(HotkeyKind::PushToTalk));
        assert_eq!(
            rx.try_recv().unwrap(),
            HotkeyEvent::Pressed(HotkeyKind::PushToTalk)
        );

        assert_eq!(
            mock.inserter()
                .insert("hello", InsertStrategy::Auto)
                .unwrap(),
            PasteOutcome::Pasted
        );
        assert_eq!(
            mock.inserter.take_inserted(),
            vec![("hello".to_string(), InsertStrategy::Auto)]
        );

        mock.keychain().set_secret("openai", "sk-test").unwrap();
        assert_eq!(
            mock.keychain().get_secret("openai").unwrap().as_deref(),
            Some("sk-test")
        );
        mock.keychain().delete_secret("openai").unwrap();
        assert_eq!(mock.keychain().get_secret("openai").unwrap(), None);

        assert!(!mock.autostart().is_enabled().unwrap());
        mock.autostart().set_enabled(true).unwrap();
        assert!(mock.autostart().is_enabled().unwrap());

        let guard = MockSingleInstanceGuard::new(true);
        assert!(guard.is_primary());
    }
}
