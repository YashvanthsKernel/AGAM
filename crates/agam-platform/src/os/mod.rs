pub mod shared;

#[cfg(target_os = "windows")]
pub mod windows;

#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(target_os = "linux")]
pub mod linux;

use agam_core::Result;

use crate::Platform;

/// Create the default `Platform` implementation for the current host OS.
pub fn create_platform() -> Result<Box<dyn Platform>> {
    #[cfg(target_os = "windows")]
    {
        Ok(Box::new(windows::WindowsPlatform::new()?))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(macos::MacOsPlatform::new()?))
    }
    #[cfg(target_os = "linux")]
    {
        Ok(Box::new(linux::LinuxPlatform::new()?))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        Err(agam_core::AgamError::NotSupported(
            "unsupported operating system".into(),
        ))
    }
}
