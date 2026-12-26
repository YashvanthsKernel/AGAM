//! Short synthesized sound cues played via `rodio` with silent fallback on headless systems.

use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;

/// Embedded WAV chime played when capture begins.
pub const SOUND_START_WAV: &[u8] = include_bytes!("../../../assets/sounds/start.wav");
/// Embedded WAV chime played when capture stops.
pub const SOUND_STOP_WAV: &[u8] = include_bytes!("../../../assets/sounds/stop.wav");
/// Embedded WAV chime played when text is inserted/copied.
pub const SOUND_PASTE_WAV: &[u8] = include_bytes!("../../../assets/sounds/paste.wav");
/// Embedded WAV chime played on error.
pub const SOUND_ERROR_WAV: &[u8] = include_bytes!("../../../assets/sounds/error.wav");

/// Logical sound cue triggered by dictation state transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SoundCue {
    Start,
    Stop,
    Paste,
    Error,
}

impl SoundCue {
    pub fn wav_bytes(self) -> &'static [u8] {
        match self {
            Self::Start => SOUND_START_WAV,
            Self::Stop => SOUND_STOP_WAV,
            Self::Paste => SOUND_PASTE_WAV,
            Self::Error => SOUND_ERROR_WAV,
        }
    }
}

/// Thread-safe sound cue player that runs `rodio` on a dedicated worker thread
/// and degrades silently when no audio output device exists (e.g. headless CI).
#[derive(Clone)]
pub struct SoundPlayer {
    enabled: Arc<AtomicBool>,
    has_device: Arc<AtomicBool>,
    tx: mpsc::Sender<SoundCue>,
}

impl Default for SoundPlayer {
    fn default() -> Self {
        Self::new(true)
    }
}

impl SoundPlayer {
    pub fn new(enabled: bool) -> Self {
        let (tx, rx) = mpsc::channel::<SoundCue>();
        let has_device = Arc::new(AtomicBool::new(false));
        let has_device_bg = Arc::clone(&has_device);

        let _ = thread::Builder::new()
            .name("agam-sound-cues".into())
            .spawn(move || {
                let sink = match rodio::DeviceSinkBuilder::open_default_sink() {
                    Ok(s) => {
                        has_device_bg.store(true, Ordering::Release);
                        s
                    }
                    Err(e) => {
                        tracing::debug!(error = %e, "no audio output device; sound cues disabled");
                        return;
                    }
                };
                while let Ok(cue) = rx.recv() {
                    let cursor = Cursor::new(cue.wav_bytes());
                    match rodio::Decoder::new(cursor) {
                        Ok(source) => {
                            sink.mixer().add(source);
                        }
                        Err(e) => {
                            tracing::warn!(?cue, error = %e, "failed to decode embedded sound cue");
                        }
                    }
                }
            });

        Self {
            enabled: Arc::new(AtomicBool::new(enabled)),
            has_device,
            tx,
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn has_output_device(&self) -> bool {
        self.has_device.load(Ordering::Acquire)
    }

    pub fn play(&self, cue: SoundCue) {
        if !self.is_enabled() {
            return;
        }
        let _ = self.tx.send(cue);
    }
}

/// Validate all embedded WAV sound cue assets (used by tests and `--headless-smoke`).
pub fn validate_embedded_sounds() -> agam_core::Result<usize> {
    for cue in [
        SoundCue::Start,
        SoundCue::Stop,
        SoundCue::Paste,
        SoundCue::Error,
    ] {
        let bytes = cue.wav_bytes();
        if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
            return Err(agam_core::AgamError::Other(format!(
                "invalid WAV header for sound cue {cue:?}"
            )));
        }
    }
    Ok(4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_wavs_have_valid_riff_headers() {
        assert_eq!(validate_embedded_sounds().unwrap(), 4);
        for cue in [
            SoundCue::Start,
            SoundCue::Stop,
            SoundCue::Paste,
            SoundCue::Error,
        ] {
            assert!(cue.wav_bytes().len() > 1000);
        }
    }
}
