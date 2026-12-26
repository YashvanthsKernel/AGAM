use agam_core::Result;

use crate::{PermissionStatus, Permissions};

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
}

/// Check macOS Accessibility trust without displaying a system prompt.
pub fn is_accessibility_trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// Probe macOS Accessibility, Microphone, and Screen/System Audio capture permissions.
pub fn query_permissions() -> Result<Permissions> {
    let accessibility = if is_accessibility_trusted() {
        PermissionStatus::Granted
    } else {
        PermissionStatus::Denied
    };

    // TODO(macOS-runner): Query AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio
    // and CGPreflightScreenCaptureAccess().
    Ok(Permissions {
        microphone: PermissionStatus::NotDetermined,
        accessibility,
        screen_audio_capture: PermissionStatus::NotDetermined,
    })
}
