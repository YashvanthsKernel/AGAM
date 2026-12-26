use agam_core::Result;

use crate::KeychainStore;
use crate::os::shared::{KEYCHAIN_SERVICE, KeyringStore};

/// Windows Credential Manager store backed by `keyring`.
#[derive(Debug, Clone)]
pub struct WindowsKeychainStore {
    inner: KeyringStore,
}

impl WindowsKeychainStore {
    pub fn new() -> Self {
        Self {
            inner: KeyringStore::new(KEYCHAIN_SERVICE),
        }
    }
}

impl Default for WindowsKeychainStore {
    fn default() -> Self {
        Self::new()
    }
}

impl KeychainStore for WindowsKeychainStore {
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
