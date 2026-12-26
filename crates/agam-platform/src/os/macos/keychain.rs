use agam_core::Result;

use crate::KeychainStore;
use crate::os::shared::{KEYCHAIN_SERVICE, KeyringStore};

/// macOS Keychain Services store backed by `keyring`.
#[derive(Debug, Clone)]
pub struct MacOsKeychainStore {
    inner: KeyringStore,
}

impl MacOsKeychainStore {
    pub fn new() -> Self {
        Self {
            inner: KeyringStore::new(KEYCHAIN_SERVICE),
        }
    }
}

impl Default for MacOsKeychainStore {
    fn default() -> Self {
        Self::new()
    }
}

impl KeychainStore for MacOsKeychainStore {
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
