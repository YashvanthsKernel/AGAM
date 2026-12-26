use agam_core::Result;

use crate::MicActivityMonitor;

/// macOS microphone activity monitor designed around CoreAudio
/// (`kAudioHardwarePropertyDefaultInputDevice` + `kAudioDevicePropertyDeviceIsRunningSomewhere`).
pub struct MacOsMicActivityMonitor;

impl MacOsMicActivityMonitor {
    pub fn new() -> Self {
        Self
    }
}

impl Default for MacOsMicActivityMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl MicActivityMonitor for MacOsMicActivityMonitor {
    fn active_mic_apps(&self) -> Result<Vec<String>> {
        // TODO(macOS-runner): Query CoreAudio `kAudioDevicePropertyDeviceIsRunningSomewhere`
        // and cross-reference `kAudioHardwarePropertyProcessObjectList`.
        Ok(Vec::new())
    }
}
