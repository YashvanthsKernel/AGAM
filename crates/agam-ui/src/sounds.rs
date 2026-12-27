//! Short synthesized sound cues played via `rodio` with silent fallback on headless systems.

use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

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

enum AudioCommand {
    Cue(SoundCue),
    PlayClip { id: String, bytes: Vec<u8> },
    StopClip,
}

type ClipFinishedCb = Arc<dyn Fn(String) + Send + Sync + 'static>;

/// Thread-safe audio player that runs `rodio` on a dedicated worker thread for
/// both short sound cues and stored dictation clip playback, degrading silently
/// when no audio output device exists (e.g. headless CI). Zero idle wakeups.
#[derive(Clone)]
pub struct SoundPlayer {
    enabled: Arc<AtomicBool>,
    has_device: Arc<AtomicBool>,
    playing_id: Arc<Mutex<Option<String>>>,
    on_finished: Arc<Mutex<Option<ClipFinishedCb>>>,
    tx: mpsc::Sender<AudioCommand>,
}

impl Default for SoundPlayer {
    fn default() -> Self {
        Self::new(true)
    }
}

impl SoundPlayer {
    pub fn new(enabled: bool) -> Self {
        let (tx, rx) = mpsc::channel::<AudioCommand>();
        let has_device = Arc::new(AtomicBool::new(false));
        let playing_id: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let on_finished: Arc<Mutex<Option<ClipFinishedCb>>> = Arc::new(Mutex::new(None));

        let has_device_bg = Arc::clone(&has_device);
        let playing_id_bg = Arc::clone(&playing_id);
        let on_finished_bg = Arc::clone(&on_finished);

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

                let mut active_player: Option<(String, rodio::Player)> = None;

                let notify_finished = |id: String| {
                    {
                        let mut cur = playing_id_bg.lock().expect("playing_id lock");
                        if cur.as_deref() == Some(id.as_str()) {
                            *cur = None;
                        }
                    }
                    if let Some(cb) = on_finished_bg.lock().expect("on_finished lock").clone() {
                        cb(id);
                    }
                };

                loop {
                    let cmd = if active_player.is_some() {
                        match rx.recv_timeout(Duration::from_millis(120)) {
                            Ok(c) => Some(c),
                            Err(mpsc::RecvTimeoutError::Timeout) => None,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    } else {
                        match rx.recv() {
                            Ok(c) => Some(c),
                            Err(_) => break,
                        }
                    };

                    if let Some(c) = cmd {
                        match c {
                            AudioCommand::Cue(cue) => {
                                let cursor = Cursor::new(cue.wav_bytes());
                                match rodio::Decoder::new(cursor) {
                                    Ok(source) => {
                                        sink.mixer().add(source);
                                    }
                                    Err(e) => {
                                        tracing::warn!(
                                            ?cue,
                                            error = %e,
                                            "failed to decode embedded sound cue"
                                        );
                                    }
                                }
                            }
                            AudioCommand::PlayClip { id, bytes } => {
                                if let Some((prev_id, prev)) = active_player.take() {
                                    prev.stop();
                                    notify_finished(prev_id);
                                }
                                let cursor = Cursor::new(bytes);
                                match rodio::Decoder::new(cursor) {
                                    Ok(source) => {
                                        let player = rodio::Player::connect_new(sink.mixer());
                                        player.append(source);
                                        {
                                            let mut cur =
                                                playing_id_bg.lock().expect("playing_id lock");
                                            *cur = Some(id.clone());
                                        }
                                        active_player = Some((id, player));
                                    }
                                    Err(e) => {
                                        tracing::warn!(
                                            clip_id = %id,
                                            error = %e,
                                            "failed to decode recorded audio clip"
                                        );
                                        notify_finished(id);
                                    }
                                }
                            }
                            AudioCommand::StopClip => {
                                if let Some((prev_id, prev)) = active_player.take() {
                                    prev.stop();
                                    notify_finished(prev_id);
                                }
                            }
                        }
                    }

                    if let Some((_, player)) = active_player.as_ref()
                        && player.empty()
                        && let Some((done_id, _)) = active_player.take()
                    {
                        notify_finished(done_id);
                    }
                }
            });

        Self {
            enabled: Arc::new(AtomicBool::new(enabled)),
            has_device,
            playing_id,
            on_finished,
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

    pub fn playing_id(&self) -> Option<String> {
        self.playing_id.lock().expect("playing_id lock").clone()
    }

    pub fn set_on_clip_finished(&self, cb: impl Fn(String) + Send + Sync + 'static) {
        *self.on_finished.lock().expect("on_finished lock") = Some(Arc::new(cb));
    }

    pub fn play(&self, cue: SoundCue) {
        if !self.is_enabled() {
            return;
        }
        let _ = self.tx.send(AudioCommand::Cue(cue));
    }

    /// Play a stored dictation audio clip (PCM16 WAV). Does not depend on the
    /// sound-cues toggle so users can always inspect their own recordings.
    pub fn play_wav_bytes(&self, id: String, bytes: Vec<u8>) -> std::result::Result<(), String> {
        if !is_valid_wav_header(&bytes) {
            return Err("Recording format is unsupported or corrupted.".into());
        }
        if !self.has_output_device() {
            return Err("No audio output device available.".into());
        }
        self.tx
            .send(AudioCommand::PlayClip { id, bytes })
            .map_err(|_| "Audio playback thread is unavailable.".into())
    }

    pub fn stop_clip(&self) {
        let _ = self.tx.send(AudioCommand::StopClip);
    }
}

/// Returns `true` when `bytes` begins with a valid RIFF/WAVE header.
pub fn is_valid_wav_header(bytes: &[u8]) -> bool {
    bytes.len() >= 44 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE"
}

/// Validate all embedded WAV sound cue assets (used by tests and `--headless-smoke`).
pub fn validate_embedded_sounds() -> agam_core::Result<usize> {
    for cue in [
        SoundCue::Start,
        SoundCue::Stop,
        SoundCue::Paste,
        SoundCue::Error,
    ] {
        if !is_valid_wav_header(cue.wav_bytes()) {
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

    #[test]
    fn rejects_invalid_clip_headers() {
        assert!(!is_valid_wav_header(&[]));
        assert!(!is_valid_wav_header(b"OggSnotawavclipatall"));
        assert!(is_valid_wav_header(SOUND_START_WAV));
    }
}
