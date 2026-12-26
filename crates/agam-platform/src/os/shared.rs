use agam_core::{AgamError, Result};
use keyring::Entry;
use single_instance::SingleInstance;

use crate::{KeychainStore, SingleInstanceGuard};

/// Default service namespace used in OS credential stores.
pub const KEYCHAIN_SERVICE: &str = "agam";

/// Cross-platform `KeychainStore` backed by the `keyring` crate (Windows Credential Manager,
/// macOS Keychain Services, Linux Secret Service).
#[derive(Debug, Clone)]
pub struct KeyringStore {
    service: String,
}

impl Default for KeyringStore {
    fn default() -> Self {
        Self::new(KEYCHAIN_SERVICE)
    }
}

impl KeyringStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }
}

impl KeychainStore for KeyringStore {
    fn set_secret(&self, key: &str, value: &str) -> Result<()> {
        let entry = Entry::new(&self.service, key)
            .map_err(|e| AgamError::Platform(format!("keychain open failed for '{key}': {e}")))?;
        entry
            .set_password(value)
            .map_err(|e| AgamError::Platform(format!("keychain set failed for '{key}': {e}")))
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>> {
        let entry = Entry::new(&self.service, key)
            .map_err(|e| AgamError::Platform(format!("keychain open failed for '{key}': {e}")))?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(AgamError::Platform(format!(
                "keychain get failed for '{key}': {e}"
            ))),
        }
    }

    fn delete_secret(&self, key: &str) -> Result<()> {
        let entry = Entry::new(&self.service, key)
            .map_err(|e| AgamError::Platform(format!("keychain open failed for '{key}': {e}")))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(AgamError::Platform(format!(
                "keychain delete failed for '{key}': {e}"
            ))),
        }
    }
}

/// Cross-platform `SingleInstanceGuard` backed by the `single-instance` crate.
pub struct SharedSingleInstanceGuard {
    inner: SingleInstance,
}

impl SharedSingleInstanceGuard {
    pub fn acquire(name: &str) -> Result<Self> {
        let inner = SingleInstance::new(name)
            .map_err(|e| AgamError::Platform(format!("single-instance lock failed: {e}")))?;
        Ok(Self { inner })
    }
}

impl SingleInstanceGuard for SharedSingleInstanceGuard {
    fn is_primary(&self) -> bool {
        self.inner.is_single()
    }
}
