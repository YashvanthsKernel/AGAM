use agam_core::Result;

use crate::SingleInstanceGuard;
use crate::os::shared::SharedSingleInstanceGuard;

/// Windows single-instance guard backed by a named mutex via `single-instance`.
pub struct WindowsSingleInstanceGuard {
    inner: SharedSingleInstanceGuard,
}

impl WindowsSingleInstanceGuard {
    pub fn acquire(name: &str) -> Result<Self> {
        Ok(Self {
            inner: SharedSingleInstanceGuard::acquire(name)?,
        })
    }
}

impl SingleInstanceGuard for WindowsSingleInstanceGuard {
    fn is_primary(&self) -> bool {
        self.inner.is_primary()
    }
}
