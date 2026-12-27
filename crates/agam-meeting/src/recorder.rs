use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use agam_core::{AgamError, Result};
use chrono::Utc;
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use serde::{Deserialize, Serialize};
use tracing::{debug, warn};
use uuid::Uuid;

use crate::MeetingState;

const MANIFEST_FILE: &str = "manifest.json";

/// Audio stream captured during a dual-channel meeting recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioChannel {
    /// Local microphone stream (always attributed to `"You"`).
    Mic,
    /// System loopback stream (remote participants).
    Loopback,
}

impl AudioChannel {
    fn prefix(self) -> &'static str {
        match self {
            Self::Mic => "mic",
            Self::Loopback => "loop",
        }
    }
}

/// Metadata for a single flushed WAV chunk file inside the session directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkMeta {
    pub index: u64,
    pub channel: AudioChannel,
    pub file_name: String,
    pub start_sample: u64,
    pub sample_count: u64,
}

/// Crash-safe session manifest atomically persisted after each chunk flush.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionManifest {
    pub meeting_id: String,
    pub title: String,
    pub app_name: Option<String>,
    pub sample_rate: u32,
    pub started_at_ms: i64,
    pub stopped_at_ms: Option<i64>,
    pub state: MeetingState,
    pub chunks: Vec<ChunkMeta>,
}

/// Configuration for [`ChunkedRecorder`].
#[derive(Debug, Clone, Copy)]
pub struct RecorderConfig {
    pub sample_rate: u32,
    /// Number of samples buffered per channel before flushing a WAV chunk to disk.
    pub chunk_samples: usize,
}

impl Default for RecorderConfig {
    fn default() -> Self {
        Self {
            sample_rate: 16_000,
            chunk_samples: 16_000 * 10, // 10-second chunks
        }
    }
}

/// Report describing artifacts recovered or skipped during [`ChunkedRecorder::recover_with_report`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecoveryReport {
    pub adopted_orphans: Vec<String>,
    pub skipped_unreadable: Vec<String>,
}

/// Dual-stream crash-safe chunked meeting recorder.
///
/// Writes incremental 16-bit mono PCM WAV chunk files for both the local microphone (`Mic`)
/// and remote loopback (`Loopback`) channels, and atomically updates `manifest.json` after
/// every chunk. On restart after a crash, [`ChunkedRecorder::recover`] reloads `manifest.json`
/// and adopts any valid orphaned chunk files written right before the crash.
pub struct ChunkedRecorder {
    dir: PathBuf,
    config: RecorderConfig,
    manifest: SessionManifest,
    mic_buf: Vec<f32>,
    loop_buf: Vec<f32>,
    mic_samples_total: u64,
    loop_samples_total: u64,
    next_mic_index: u64,
    next_loop_index: u64,
}

impl ChunkedRecorder {
    /// Start a new recording session inside `session_dir`.
    pub fn start(
        session_dir: impl AsRef<Path>,
        title: impl Into<String>,
        app_name: Option<String>,
        config: RecorderConfig,
    ) -> Result<Self> {
        if config.sample_rate == 0 || config.chunk_samples == 0 {
            return Err(AgamError::Meeting(
                "recorder sample_rate and chunk_samples must be > 0".into(),
            ));
        }
        let dir = session_dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir)?;

        let manifest = SessionManifest {
            meeting_id: Uuid::now_v7().to_string(),
            title: title.into(),
            app_name,
            sample_rate: config.sample_rate,
            started_at_ms: Utc::now().timestamp_millis(),
            stopped_at_ms: None,
            state: MeetingState::Recording,
            chunks: Vec::new(),
        };

        let recorder = Self {
            dir,
            config,
            manifest,
            mic_buf: Vec::with_capacity(config.chunk_samples),
            loop_buf: Vec::with_capacity(config.chunk_samples),
            mic_samples_total: 0,
            loop_samples_total: 0,
            next_mic_index: 1,
            next_loop_index: 1,
        };
        recorder.persist_manifest()?;
        Ok(recorder)
    }

    /// Read a session's `manifest.json` without mutating files or adopting orphans.
    pub fn peek_manifest(session_dir: impl AsRef<Path>) -> Result<SessionManifest> {
        let manifest_path = session_dir.as_ref().join(MANIFEST_FILE);
        let raw = fs::read_to_string(&manifest_path)?;
        Ok(serde_json::from_str(&raw)?)
    }

    /// Recover an existing session directory after a crash or restart.
    ///
    /// Reads `manifest.json` if present, then scans the directory for any orphaned
    /// `mic_*.wav` / `loop_*.wav` chunk files not yet recorded in the manifest.
    pub fn recover(session_dir: impl AsRef<Path>) -> Result<Self> {
        let (rec, _) = Self::recover_with_report(session_dir)?;
        Ok(rec)
    }

    /// Recover an existing session directory and return a report of adopted/skipped chunks.
    pub fn recover_with_report(session_dir: impl AsRef<Path>) -> Result<(Self, RecoveryReport)> {
        let dir = session_dir.as_ref().to_path_buf();
        let manifest_path = dir.join(MANIFEST_FILE);
        if !manifest_path.exists() {
            return Err(AgamError::Meeting(format!(
                "missing session manifest at {}",
                manifest_path.display()
            )));
        }
        let raw = fs::read_to_string(&manifest_path)?;
        let mut manifest: SessionManifest = serde_json::from_str(&raw)?;
        let mut report = RecoveryReport::default();

        let mut known_files: HashSet<String> = manifest
            .chunks
            .iter()
            .map(|c| c.file_name.clone())
            .collect();

        // Adopt valid orphaned WAV chunks on disk that weren't yet committed to manifest.json.
        let mut orphans = Vec::new();
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let fname = entry.file_name().to_string_lossy().to_string();
            if known_files.contains(&fname) || !fname.ends_with(".wav") {
                continue;
            }
            let parsed = parse_chunk_filename(&fname);
            if let Some((channel, index)) = parsed {
                match read_wav_sample_count(&entry.path()) {
                    Ok(sample_count) if sample_count > 0 => {
                        orphans.push((channel, index, fname, sample_count));
                    }
                    Ok(_) => {
                        report.skipped_unreadable.push(fname);
                    }
                    Err(e) => {
                        warn!(file = %fname, error = %e, "skipping unreadable orphan chunk");
                        report.skipped_unreadable.push(fname);
                    }
                }
            }
        }
        orphans.sort_by_key(|(_, idx, fname, _)| (*idx, fname.clone()));
        report.skipped_unreadable.sort();

        let mut mic_samples_total = manifest
            .chunks
            .iter()
            .filter(|c| c.channel == AudioChannel::Mic)
            .map(|c| c.start_sample + c.sample_count)
            .max()
            .unwrap_or(0);
        let mut loop_samples_total = manifest
            .chunks
            .iter()
            .filter(|c| c.channel == AudioChannel::Loopback)
            .map(|c| c.start_sample + c.sample_count)
            .max()
            .unwrap_or(0);
        let mut next_mic_index = manifest
            .chunks
            .iter()
            .filter(|c| c.channel == AudioChannel::Mic)
            .map(|c| c.index + 1)
            .max()
            .unwrap_or(1);
        let mut next_loop_index = manifest
            .chunks
            .iter()
            .filter(|c| c.channel == AudioChannel::Loopback)
            .map(|c| c.index + 1)
            .max()
            .unwrap_or(1);

        for (channel, index, file_name, sample_count) in orphans {
            let start_sample = match channel {
                AudioChannel::Mic => {
                    let s = mic_samples_total;
                    mic_samples_total += sample_count;
                    next_mic_index = next_mic_index.max(index + 1);
                    s
                }
                AudioChannel::Loopback => {
                    let s = loop_samples_total;
                    loop_samples_total += sample_count;
                    next_loop_index = next_loop_index.max(index + 1);
                    s
                }
            };
            known_files.insert(file_name.clone());
            report.adopted_orphans.push(file_name.clone());
            manifest.chunks.push(ChunkMeta {
                index,
                channel,
                file_name,
                start_sample,
                sample_count,
            });
            debug!(?channel, index, sample_count, "recovered orphan chunk");
        }

        let config = RecorderConfig {
            sample_rate: manifest.sample_rate,
            chunk_samples: manifest.sample_rate as usize * 10,
        };
        let rec = Self {
            dir,
            config,
            manifest,
            mic_buf: Vec::new(),
            loop_buf: Vec::new(),
            mic_samples_total,
            loop_samples_total,
            next_mic_index,
            next_loop_index,
        };
        rec.persist_manifest()?;
        Ok((rec, report))
    }

    /// Persist a finalized recovery state to `manifest.json` so subsequent startups
    /// do not recover or duplicate this session again.
    pub fn mark_recovered(&mut self, stopped_at_ms: i64, state: MeetingState) -> Result<()> {
        self.manifest.stopped_at_ms = Some(stopped_at_ms);
        self.manifest.state = state;
        self.persist_manifest()
    }

    pub fn session_dir(&self) -> &Path {
        &self.dir
    }

    pub fn manifest(&self) -> &SessionManifest {
        &self.manifest
    }

    pub fn state(&self) -> MeetingState {
        self.manifest.state
    }

    /// Estimated recorded duration in milliseconds (max of both streams).
    pub fn duration_ms(&self) -> u64 {
        let max_samples = self
            .mic_samples_total
            .saturating_add(self.mic_buf.len() as u64)
            .max(
                self.loop_samples_total
                    .saturating_add(self.loop_buf.len() as u64),
            );
        max_samples.saturating_mul(1_000) / u64::from(self.config.sample_rate)
    }

    /// Append mono PCM samples for `channel`, flushing full chunks incrementally to disk.
    ///
    /// Samples pushed while paused are ignored. Returns the number of chunks flushed.
    pub fn push_samples(&mut self, channel: AudioChannel, samples: &[f32]) -> Result<usize> {
        if self.manifest.state == MeetingState::Paused {
            return Ok(0);
        }
        if self.manifest.state != MeetingState::Recording {
            return Err(AgamError::InvalidState(format!(
                "cannot push audio in state {:?}",
                self.manifest.state
            )));
        }

        match channel {
            AudioChannel::Mic => self.mic_buf.extend_from_slice(samples),
            AudioChannel::Loopback => self.loop_buf.extend_from_slice(samples),
        }

        let mut flushed = 0usize;
        while self.buf_len(channel) >= self.config.chunk_samples {
            self.flush_n(channel, self.config.chunk_samples)?;
            flushed += 1;
        }
        Ok(flushed)
    }

    /// Flush any buffered partial chunks without changing state.
    pub fn flush_all(&mut self) -> Result<()> {
        let mic_len = self.mic_buf.len();
        if mic_len > 0 {
            self.flush_n(AudioChannel::Mic, mic_len)?;
        }
        let loop_len = self.loop_buf.len();
        if loop_len > 0 {
            self.flush_n(AudioChannel::Loopback, loop_len)?;
        }
        Ok(())
    }

    /// Pause recording (flushing buffered audio so nothing is lost while paused).
    pub fn pause(&mut self) -> Result<()> {
        if self.manifest.state != MeetingState::Recording {
            return Err(AgamError::InvalidState(format!(
                "cannot pause from state {:?}",
                self.manifest.state
            )));
        }
        self.flush_all()?;
        self.manifest.state = MeetingState::Paused;
        self.persist_manifest()
    }

    /// Resume a paused recording.
    pub fn resume(&mut self) -> Result<()> {
        if self.manifest.state != MeetingState::Paused {
            return Err(AgamError::InvalidState(format!(
                "cannot resume from state {:?}",
                self.manifest.state
            )));
        }
        self.manifest.state = MeetingState::Recording;
        self.persist_manifest()
    }

    /// Flush remaining buffered audio, finalize `manifest.json`, and return it.
    pub fn stop(&mut self) -> Result<SessionManifest> {
        if !matches!(
            self.manifest.state,
            MeetingState::Recording | MeetingState::Paused
        ) {
            return Err(AgamError::InvalidState(format!(
                "cannot stop from state {:?}",
                self.manifest.state
            )));
        }
        self.flush_all()?;
        self.manifest.stopped_at_ms = Some(Utc::now().timestamp_millis());
        self.manifest.state = MeetingState::Processing;
        self.persist_manifest()?;
        Ok(self.manifest.clone())
    }

    /// Concatenate all flushed chunk files for `channel` in chunk-index order.
    pub fn load_channel_audio(&self, channel: AudioChannel) -> Result<Vec<f32>> {
        let mut chunks: Vec<&ChunkMeta> = self
            .manifest
            .chunks
            .iter()
            .filter(|c| c.channel == channel)
            .collect();
        chunks.sort_by_key(|c| c.index);

        let mut samples = Vec::new();
        for chunk in chunks {
            let path = self.dir.join(&chunk.file_name);
            let mut reader = WavReader::open(&path)
                .map_err(|e| AgamError::Meeting(format!("failed to read chunk {path:?}: {e}")))?;
            for s in reader.samples::<i16>() {
                let v = s.map_err(|e| AgamError::Meeting(format!("corrupt sample: {e}")))?;
                samples.push(f32::from(v) / f32::from(i16::MAX));
            }
        }
        Ok(samples)
    }

    fn buf_len(&self, channel: AudioChannel) -> usize {
        match channel {
            AudioChannel::Mic => self.mic_buf.len(),
            AudioChannel::Loopback => self.loop_buf.len(),
        }
    }

    fn flush_n(&mut self, channel: AudioChannel, n: usize) -> Result<()> {
        let (drained, index, start_sample) = match channel {
            AudioChannel::Mic => {
                let d: Vec<f32> = self.mic_buf.drain(..n).collect();
                let idx = self.next_mic_index;
                self.next_mic_index += 1;
                let start = self.mic_samples_total;
                self.mic_samples_total += d.len() as u64;
                (d, idx, start)
            }
            AudioChannel::Loopback => {
                let d: Vec<f32> = self.loop_buf.drain(..n).collect();
                let idx = self.next_loop_index;
                self.next_loop_index += 1;
                let start = self.loop_samples_total;
                self.loop_samples_total += d.len() as u64;
                (d, idx, start)
            }
        };

        let file_name = format!("{}_{:06}.wav", channel.prefix(), index);
        let target = self.dir.join(&file_name);
        let tmp = self.dir.join(format!("{file_name}.tmp"));

        write_wav_i16(&tmp, self.config.sample_rate, &drained)?;
        fs::rename(&tmp, &target)?;

        self.manifest.chunks.push(ChunkMeta {
            index,
            channel,
            file_name,
            start_sample,
            sample_count: drained.len() as u64,
        });
        self.persist_manifest()?;
        Ok(())
    }

    fn persist_manifest(&self) -> Result<()> {
        let path = self.dir.join(MANIFEST_FILE);
        let tmp = self.dir.join("manifest.json.tmp");
        let encoded = serde_json::to_vec_pretty(&self.manifest)?;
        fs::write(&tmp, encoded)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }
}

fn write_wav_i16(path: &Path, sample_rate: u32, samples: &[f32]) -> Result<()> {
    let spec = WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut writer = WavWriter::create(path, spec)
        .map_err(|e| AgamError::Meeting(format!("failed to create WAV chunk {path:?}: {e}")))?;
    for &s in samples {
        let clamped = (s.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
        writer
            .write_sample(clamped)
            .map_err(|e| AgamError::Meeting(format!("failed to write WAV sample: {e}")))?;
    }
    writer
        .finalize()
        .map_err(|e| AgamError::Meeting(format!("failed to finalize WAV chunk: {e}")))?;
    Ok(())
}

fn read_wav_sample_count(path: &Path) -> Result<u64> {
    let reader = WavReader::open(path)
        .map_err(|e| AgamError::Meeting(format!("failed to open WAV chunk {path:?}: {e}")))?;
    Ok(u64::from(reader.len()))
}

fn parse_chunk_filename(name: &str) -> Option<(AudioChannel, u64)> {
    let stem = name.strip_suffix(".wav")?;
    if let Some(num) = stem.strip_prefix("mic_") {
        return Some((AudioChannel::Mic, num.parse().ok()?));
    }
    if let Some(num) = stem.strip_prefix("loop_") {
        return Some((AudioChannel::Loopback, num.parse().ok()?));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunked_recording_pause_resume_and_crash_recovery() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cfg = RecorderConfig {
            sample_rate: 16_000,
            chunk_samples: 1_000,
        };

        let mut rec = ChunkedRecorder::start(dir.path(), "Design Review", Some("Zoom".into()), cfg)
            .expect("start");

        let mic_sig = vec![0.25f32; 1_500];
        let loop_sig = vec![-0.25f32; 1_000];
        assert_eq!(
            rec.push_samples(AudioChannel::Mic, &mic_sig).expect("mic"),
            1
        );
        assert_eq!(
            rec.push_samples(AudioChannel::Loopback, &loop_sig)
                .expect("loop"),
            1
        );

        rec.pause().expect("pause");
        assert_eq!(
            rec.push_samples(AudioChannel::Mic, &[0.5; 2_000])
                .expect("ignored"),
            0
        );
        rec.resume().expect("resume");

        // Simulate an orphan chunk written right before a crash (not yet in manifest.json).
        write_wav_i16(
            &dir.path().join("loop_000002.wav"),
            16_000,
            &vec![0.1f32; 500],
        )
        .expect("orphan");
        drop(rec);

        let mut recovered = ChunkedRecorder::recover(dir.path()).expect("recover");
        let mic_audio = recovered
            .load_channel_audio(AudioChannel::Mic)
            .expect("load mic");
        let loop_audio = recovered
            .load_channel_audio(AudioChannel::Loopback)
            .expect("load loop");
        assert_eq!(mic_audio.len(), 1_500);
        assert_eq!(loop_audio.len(), 1_500);

        let manifest = recovered.stop().expect("stop");
        assert_eq!(manifest.state, MeetingState::Processing);
        assert!(manifest.stopped_at_ms.is_some());
    }
}
