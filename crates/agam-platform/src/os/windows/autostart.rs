use agam_core::{AgamError, Result};
use auto_launch::{AutoLaunch, AutoLaunchBuilder, WindowsEnableMode};

use crate::AutostartService;

/// Windows launch-at-login service backed by `auto-launch` (`HKCU\...\Run`).
pub struct WindowsAutostartService {
    inner: AutoLaunch,
}

impl WindowsAutostartService {
    pub fn new() -> Result<Self> {
        let exe = std::env::current_exe()
            .map_err(|e| AgamError::Platform(format!("failed to resolve current exe: {e}")))?;
        let exe_str = exe.to_string_lossy();
        let inner = AutoLaunchBuilder::new()
            .set_app_name("Agam")
            .set_app_path(exe_str.as_ref())
            .set_args(&["--tray-only"])
            .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
            .build()
            .map_err(|e| AgamError::Platform(format!("auto-launch init failed: {e}")))?;
        Ok(Self { inner })
    }
}

impl AutostartService for WindowsAutostartService {
    fn is_enabled(&self) -> Result<bool> {
        self.inner
            .is_enabled()
            .map_err(|e| AgamError::Platform(format!("auto-launch query failed: {e}")))
    }

    fn set_enabled(&self, enabled: bool) -> Result<()> {
        if enabled {
            self.inner
                .enable()
                .map_err(|e| AgamError::Platform(format!("auto-launch enable failed: {e}")))
        } else if self.is_enabled()? {
            self.inner
                .disable()
                .map_err(|e| AgamError::Platform(format!("auto-launch disable failed: {e}")))
        } else {
            Ok(())
        }
    }
}
