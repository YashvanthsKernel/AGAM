use std::collections::BTreeSet;
use std::path::Path;

use agam_core::{AgamError, Result};
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
    MMDeviceEnumerator, eCapture, eConsole,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::Interface;

use crate::MicActivityMonitor;
use crate::os::windows::context::{ComGuard, query_process_exe_path};

/// WASAPI capture-session monitor that detects other processes actively holding the microphone.
pub struct WindowsMicActivityMonitor;

impl WindowsMicActivityMonitor {
    pub fn new() -> Self {
        Self
    }
}

impl Default for WindowsMicActivityMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl MicActivityMonitor for WindowsMicActivityMonitor {
    fn active_mic_apps(&self) -> Result<Vec<String>> {
        enumerate_active_capture_apps()
    }
}

fn enumerate_active_capture_apps() -> Result<Vec<String>> {
    let _com = ComGuard::init_mta();
    let self_pid = std::process::id();
    let mut apps = BTreeSet::new();

    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| AgamError::Platform(format!("MMDeviceEnumerator failed: {e}")))?;

        // Headless machines / servers may have no capture endpoint; return empty gracefully.
        let Ok(device) = enumerator.GetDefaultAudioEndpoint(eCapture, eConsole) else {
            return Ok(Vec::new());
        };

        let mgr: IAudioSessionManager2 = match device.Activate(CLSCTX_ALL, None) {
            Ok(m) => m,
            Err(e) => {
                tracing::debug!(error = %e, "IAudioSessionManager2 activation failed");
                return Ok(Vec::new());
            }
        };

        let Ok(sessions) = mgr.GetSessionEnumerator() else {
            return Ok(Vec::new());
        };

        let count = sessions.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(ctrl) = sessions.GetSession(i) else {
                continue;
            };
            let Ok(state) = ctrl.GetState() else {
                continue;
            };
            if state != AudioSessionStateActive {
                continue;
            }
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let Ok(pid) = ctrl2.GetProcessId() else {
                continue;
            };
            if pid == 0 || pid == self_pid {
                continue;
            }

            let label = query_process_exe_path(pid)
                .and_then(|p| {
                    Path::new(&p)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .map(|s| s.to_string())
                })
                .unwrap_or_else(|| format!("pid:{pid}"));

            apps.insert(label);
        }
    }

    Ok(apps.into_iter().collect())
}
