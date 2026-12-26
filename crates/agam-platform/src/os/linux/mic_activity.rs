use agam_core::Result;

use crate::MicActivityMonitor;

/// Linux microphone activity monitor designed around PipeWire (`pw-dump`) / PulseAudio
/// (`pactl list source-outputs`) active capture stream enumeration.
pub struct LinuxMicActivityMonitor;

impl LinuxMicActivityMonitor {
    pub fn new() -> Self {
        Self
    }
}

impl Default for LinuxMicActivityMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl MicActivityMonitor for LinuxMicActivityMonitor {
    fn active_mic_apps(&self) -> Result<Vec<String>> {
        // TODO(linux-runner): Query PipeWire / PulseAudio source-outputs and filter out self PID.
        Ok(Vec::new())
    }
}
