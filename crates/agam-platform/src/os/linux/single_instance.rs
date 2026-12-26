use agam_core::Result;

use crate::SingleInstanceGuard;
use crate::os::shared::SharedSingleInstanceGuard;

/// Linux single-instance guard backed by an abstract Unix domain socket via `single-instance`.
pub struct LinuxSingleInstanceGuard {
    inner: SharedSingleInstanceGuard,
}

impl LinuxSingleInstanceGuard {
    pub fn acquire(name: &str) -> Result<Self> {
        Ok(Self {
            inner: SharedSingleInstanceGuard::acquire(name)?,
        })
    }
}

impl SingleInstanceGuard for LinuxSingleInstanceGuard {
    fn is_primary(&self) -> bool {
        self.inner.is_primary()
    }
}
