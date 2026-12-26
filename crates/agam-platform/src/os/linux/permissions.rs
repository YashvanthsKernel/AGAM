use agam_core::Result;

use crate::os::linux::LinuxSession;
use crate::{PermissionStatus, Permissions};

/// Probe Linux permissions (Wayland portals / X11 / audio).
pub fn query_permissions(session: LinuxSession) -> Result<Permissions> {
    let accessibility = match session {
        LinuxSession::X11 => PermissionStatus::NotRequired,
        LinuxSession::Wayland => PermissionStatus::NotDetermined,
        LinuxSession::Unknown => PermissionStatus::NotDetermined,
    };
    Ok(Permissions {
        microphone: PermissionStatus::Granted,
        accessibility,
        screen_audio_capture: PermissionStatus::NotDetermined,
    })
}
