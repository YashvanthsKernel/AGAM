use agam_core::Result;

use crate::SingleInstanceGuard;
use crate::os::shared::SharedSingleInstanceGuard;

/// macOS single-instance guard backed by advisory `flock` via `single-instance`.
pub struct MacOsSingleInstanceGuard {
    inner: SharedSingleInstanceGuard,
}

impl MacOsSingleInstanceGuard {
    pub fn acquire(name: &str) -> Result<Self> {
        Ok(Self {
            inner: SharedSingleInstanceGuard::acquire(name)?,
        })
    }
}

impl SingleInstanceGuard for MacOsSingleInstanceGuard {
    fn is_primary(&self) -> bool {
        self.inner.is_primary()
    }
}
