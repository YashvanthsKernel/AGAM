use agam_core::Result;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegGetValueW, RegOpenKeyExW,
};
use windows::core::PCWSTR;

use crate::{PermissionStatus, Permissions};

const MIC_CONSENT_SUBKEY: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";

/// Probe Windows permissions. Accessibility injection requires no special OS grant on Win32
/// (though UIPI prevents injecting into higher-integrity elevated windows).
pub fn query_permissions() -> Result<Permissions> {
    let microphone = query_microphone_consent();
    Ok(Permissions {
        microphone,
        accessibility: PermissionStatus::NotRequired,
        screen_audio_capture: PermissionStatus::NotRequired,
    })
}

fn query_microphone_consent() -> PermissionStatus {
    let subkey: Vec<u16> = MIC_CONSENT_SUBKEY
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let value_name: Vec<u16> = "Value".encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return PermissionStatus::NotDetermined;
        }

        let mut buf = [0u16; 64];
        let mut size_bytes = (buf.len() * std::mem::size_of::<u16>()) as u32;
        let status = RegGetValueW(
            hkey,
            PCWSTR::null(),
            PCWSTR(value_name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size_bytes),
        );
        let _ = RegCloseKey(hkey);

        if status != ERROR_SUCCESS {
            return PermissionStatus::NotDetermined;
        }

        let units = (size_bytes as usize) / std::mem::size_of::<u16>();
        let val = String::from_utf16_lossy(&buf[..units]);
        let trimmed = val.trim_end_matches('\0').trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "allow" => PermissionStatus::Granted,
            "deny" => PermissionStatus::Denied,
            _ => PermissionStatus::NotDetermined,
        }
    }
}
