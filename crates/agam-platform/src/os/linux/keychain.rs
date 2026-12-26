use agam_core::Result;

use crate::KeychainStore;
use crate::os::shared::{KEYCHAIN_SERVICE, KeyringStore};

/// Linux Secret Service credential store backed by `keyring` (`zbus-secret-service`).
#[derive(Debug, Clone)]
pub struct LinuxKeychainStore {
    inner: KeyringStore,
}

impl LinuxKeychainStore {
    pub fn new() -> Self {
        Self {
            inner: KeyringStore::new(KEYCHAIN_SERVICE),
        }
    }
}

impl Default for LinuxKeychainStore {
    fn default() -> Self {
        Self::new()
    }
}

impl KeychainStore for LinuxKeychainStore {
    fn set_secret(&self, key: &str, value: &str) -> Result<()> {
        self.inner.set_secret(key, value)
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>> {
        self.inner.get_secret(key)
    }

    fn delete_secret(&self, key: &str) -> Result<()> {
        self.inner.delete_secret(key)
    }
}
