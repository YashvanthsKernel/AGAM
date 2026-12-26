use agam_core::{AgamError, Result};
use auto_launch::{AutoLaunch, AutoLaunchBuilder, LinuxLaunchMode};

use crate::AutostartService;

/// Linux launch-at-login service backed by `auto-launch` (XDG autostart `.desktop` entry).
pub struct LinuxAutostartService {
    inner: AutoLaunch,
}

impl LinuxAutostartService {
    pub fn new() -> Result<Self> {
        let exe = std::env::current_exe()
            .map_err(|e| AgamError::Platform(format!("failed to resolve current exe: {e}")))?;
        let exe_str = exe.to_string_lossy();
        let inner = AutoLaunchBuilder::new()
            .set_app_name("Agam")
            .set_app_path(exe_str.as_ref())
            .set_linux_launch_mode(LinuxLaunchMode::XdgAutostart)
            .build()
            .map_err(|e| AgamError::Platform(format!("auto-launch init failed: {e}")))?;
        Ok(Self { inner })
    }
}

impl AutostartService for LinuxAutostartService {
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
