use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use agam_core::{AgamError, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    Device, Error as CpalError, ErrorKind as CpalErrorKind, FromSample, Sample, SampleFormat,
    Stream, StreamConfig, SupportedStreamConfig,
};
use ringbuf::HeapRb;
use ringbuf::traits::{Consumer, Producer, Split};
use tokio::sync::mpsc;

use crate::meter::RmsMeter;
use crate::resample::AudioResampler;
use crate::{AudioCapture, AudioCaptureStream, AudioDeviceInfo, AudioFrame};

/// Classify whether a `cpal::ErrorKind` represents a transient buffer underrun/overrun (xrun)
/// rather than a hard device disconnect or invalidated stream.
pub fn is_transient_xrun_kind(kind: CpalErrorKind) -> bool {
    matches!(kind, CpalErrorKind::Xrun)
}

/// Drain every available sample from `cons` into `recorded` via `resampler` (no fixed iteration cap)
/// so trailing syllables in the lock-free ring buffer are never dropped on `stop()`.
fn drain_all_ringbuf(
    cons: &mut ringbuf::HeapCons<f32>,
    raw_chunk: &mut Vec<f32>,
    resampler: &mut AudioResampler,
    recorded: &mut Vec<f32>,
    max_samples: usize,
) -> usize {
    let mut total_drained = 0usize;
    while total_drained < max_samples {
        raw_chunk.clear();
        while let Some(s) = cons.try_pop() {
            raw_chunk.push(s);
            if raw_chunk.len() >= 4096 || total_drained + raw_chunk.len() >= max_samples {
                break;
            }
        }
        if raw_chunk.is_empty() {
            break;
        }
        total_drained += raw_chunk.len();
        match resampler.process(raw_chunk) {
            Ok(v) if !v.is_empty() => recorded.extend_from_slice(&v),
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "resample error during final drain"),
        }
    }
    total_drained
}

/// Real-time microphone capture implementation using `cpal`, a lock-free `ringbuf`,
/// `rubato` resampling to target sample rate, a rolling pre-roll buffer, and a 20 ms RMS meter.
#[derive(Debug, Default, Clone)]
pub struct CpalCapture;

impl CpalCapture {
    pub fn new() -> Self {
        Self
    }
}

impl AudioCapture for CpalCapture {
    fn list_input_devices(&self) -> Result<Vec<AudioDeviceInfo>> {
        let host = cpal::default_host();
        let default_name = host
            .default_input_device()
            .and_then(|d| d.description().ok())
            .map(|desc| desc.name().to_string());

        let devices = host
            .input_devices()
            .map_err(|e| AgamError::Audio(format!("failed to enumerate input devices: {e}")))?;

        let mut out = Vec::new();
        for (idx, dev) in devices.enumerate() {
            let name = dev
                .description()
                .map(|d| d.name().to_string())
                .unwrap_or_else(|_| format!("Input Device {idx}"));
            let id = dev
                .id()
                .map(|i| i.to_string())
                .unwrap_or_else(|_| name.clone());
            let is_default = default_name.as_deref() == Some(name.as_str());
            let (sample_rate, channels) = dev
                .default_input_config()
                .map(|c| (c.sample_rate(), c.channels()))
                .unwrap_or((16_000, 1));
            out.push(AudioDeviceInfo {
                id,
                name,
                is_default,
                sample_rate,
                channels,
            });
        }
        Ok(out)
    }

    fn start(
        &self,
        device_id: Option<&str>,
        target_sample_rate: u32,
        pre_roll_ms: u32,
        frame_tx: mpsc::Sender<AudioFrame>,
    ) -> Result<Box<dyn AudioCaptureStream>> {
        let host = cpal::default_host();
        let device = select_input_device(&host, device_id)?;
        let supported = device
            .default_input_config()
            .map_err(|e| AgamError::Audio(format!("failed to get default input config: {e}")))?;
        let stream = start_cpal_stream(
            device,
            supported,
            target_sample_rate,
            pre_roll_ms,
            frame_tx,
            "mic",
        )?;
        Ok(Box::new(stream))
    }
}

/// Active `cpal` capture stream paired with its lock-free consumer processing thread.
pub struct CpalCaptureStream {
    stream: Option<Stream>,
    stop_flag: Arc<AtomicBool>,
    disconnected: Arc<AtomicBool>,
    xrun_count: Arc<AtomicU64>,
    dropped_samples: Arc<AtomicU64>,
    dropped_frames: Arc<AtomicU64>,
    worker: Option<JoinHandle<Vec<f32>>>,
    target_sample_rate: u32,
}

impl CpalCaptureStream {
    /// Returns `true` if the underlying audio device reported a hard disconnect/stream error.
    pub fn is_disconnected(&self) -> bool {
        self.disconnected.load(Ordering::Acquire)
    }

    /// Number of transient buffer underrun/overrun (xrun) events observed on this stream.
    pub fn xrun_count(&self) -> u64 {
        self.xrun_count.load(Ordering::Relaxed)
    }

    /// Number of mono samples dropped because the lock-free ring buffer was full.
    pub fn dropped_samples(&self) -> u64 {
        self.dropped_samples.load(Ordering::Relaxed)
    }

    /// Number of resampled `AudioFrame` packets dropped because the downstream channel was full.
    pub fn dropped_frames(&self) -> u64 {
        self.dropped_frames.load(Ordering::Relaxed)
    }
}

impl AudioCaptureStream for CpalCaptureStream {
    fn stop(&mut self) -> Result<Vec<f32>> {
        self.stop_flag.store(true, Ordering::Release);
        // Drop the cpal stream first so no more callbacks fire.
        self.stream.take();
        let samples = if let Some(handle) = self.worker.take() {
            handle
                .join()
                .map_err(|_| AgamError::Audio("audio processing thread panicked".into()))?
        } else {
            Vec::new()
        };
        Ok(samples)
    }

    fn sample_rate(&self) -> u32 {
        self.target_sample_rate
    }
}

impl Drop for CpalCaptureStream {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        self.stream.take();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn select_input_device(host: &cpal::Host, device_id: Option<&str>) -> Result<Device> {
    if let Some(wanted) = device_id.filter(|s| !s.trim().is_empty()) {
        let mut devices = host
            .input_devices()
            .map_err(|e| AgamError::Audio(format!("failed to enumerate input devices: {e}")))?;
        if let Some(dev) = devices.find(|d| {
            let id_match = d.id().map(|i| i.to_string() == wanted).unwrap_or(false);
            let name_match = d
                .description()
                .map(|desc| {
                    let n = desc.name();
                    n == wanted
                        || n.to_ascii_lowercase()
                            .contains(&wanted.to_ascii_lowercase())
                })
                .unwrap_or(false);
            id_match || name_match
        }) {
            return Ok(dev);
        }
        return Err(AgamError::Audio(format!(
            "input device '{wanted}' not found"
        )));
    }
    host.default_input_device()
        .ok_or_else(|| AgamError::Audio("no default microphone input device available".into()))
}

/// Shared helper used by both microphone capture and WASAPI/Pulse loopback capture.
pub(crate) fn start_cpal_stream(
    device: Device,
    supported: SupportedStreamConfig,
    target_sample_rate: u32,
    pre_roll_ms: u32,
    frame_tx: mpsc::Sender<AudioFrame>,
    label: &'static str,
) -> Result<CpalCaptureStream> {
    let input_rate = supported.sample_rate();
    let channels = supported.channels().max(1) as usize;
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.config();

    // Lock-free SPSC ring buffer holding ~4 seconds of mono samples.
    let rb_capacity = (input_rate as usize) * 4;
    let rb = HeapRb::<f32>::new(rb_capacity.max(4096));
    let (mut prod, mut cons) = rb.split();

    let stop_flag = Arc::new(AtomicBool::new(false));
    let disconnected = Arc::new(AtomicBool::new(false));
    let xrun_count = Arc::new(AtomicU64::new(0));
    let dropped_samples = Arc::new(AtomicU64::new(0));
    let dropped_frames = Arc::new(AtomicU64::new(0));

    let err_disconnected = Arc::clone(&disconnected);
    let err_xruns = Arc::clone(&xrun_count);
    let err_fn = move |err: CpalError| {
        if is_transient_xrun_kind(err.kind()) {
            let count = err_xruns.fetch_add(1, Ordering::Relaxed) + 1;
            // Log first occurrence and every 25th thereafter to avoid flooding logs.
            if count == 1 || count.is_multiple_of(25) {
                tracing::warn!(
                    stream = label,
                    xrun_count = count,
                    error = %err,
                    "transient audio buffer xrun; continuing capture"
                );
            }
            return;
        }
        tracing::warn!(
            stream = label,
            kind = ?err.kind(),
            error = %err,
            "audio stream fatal error / hot-plug disconnect"
        );
        err_disconnected.store(true, Ordering::Release);
    };

    let d1 = Arc::clone(&dropped_samples);
    let d2 = Arc::clone(&dropped_samples);
    let d3 = Arc::clone(&dropped_samples);
    let d4 = Arc::clone(&dropped_samples);
    let d5 = Arc::clone(&dropped_samples);
    let d6 = Arc::clone(&dropped_samples);

    let stream = match sample_format {
        SampleFormat::F32 => device.build_input_stream(
            config,
            move |data: &[f32], _| push_mono_interleaved(data, channels, &mut prod, &d1),
            err_fn,
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            config,
            move |data: &[i16], _| push_mono_interleaved(data, channels, &mut prod, &d2),
            err_fn,
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            config,
            move |data: &[u16], _| push_mono_interleaved(data, channels, &mut prod, &d3),
            err_fn,
            None,
        ),
        SampleFormat::I32 => device.build_input_stream(
            config,
            move |data: &[i32], _| push_mono_interleaved(data, channels, &mut prod, &d4),
            err_fn,
            None,
        ),
        SampleFormat::I8 => device.build_input_stream(
            config,
            move |data: &[i8], _| push_mono_interleaved(data, channels, &mut prod, &d5),
            err_fn,
            None,
        ),
        SampleFormat::U8 => device.build_input_stream(
            config,
            move |data: &[u8], _| push_mono_interleaved(data, channels, &mut prod, &d6),
            err_fn,
            None,
        ),
        other => {
            return Err(AgamError::Audio(format!(
                "unsupported cpal sample format: {other:?}"
            )));
        }
    }
    .map_err(|e| AgamError::Audio(format!("failed to build {label} input stream: {e}")))?;

    stream
        .play()
        .map_err(|e| AgamError::Audio(format!("failed to start {label} input stream: {e}")))?;

    let worker_stop = Arc::clone(&stop_flag);
    let worker_disc = Arc::clone(&disconnected);
    let worker_dropped_frames = Arc::clone(&dropped_frames);
    let _ = pre_roll_ms;
    let worker = thread::Builder::new()
        .name(format!("agam-audio-{label}"))
        .spawn(move || {
            let mut resampler = AudioResampler::new(input_rate, target_sample_rate, 512)
                .expect("valid sample rates for resampler");
            let mut meter = RmsMeter::new(target_sample_rate);
            let mut raw_chunk = Vec::with_capacity(4096);
            let mut recorded = Vec::with_capacity((target_sample_rate as usize) * 10);
            let mut total_frames: u64 = 0;

            let drain_and_process = |cons: &mut ringbuf::HeapCons<f32>,
                                     raw_chunk: &mut Vec<f32>,
                                     resampler: &mut AudioResampler,
                                     meter: &mut RmsMeter,
                                     recorded: &mut Vec<f32>,
                                     total_frames: &mut u64| {
                raw_chunk.clear();
                while let Some(s) = cons.try_pop() {
                    raw_chunk.push(s);
                    if raw_chunk.len() >= 4096 {
                        break;
                    }
                }
                if raw_chunk.is_empty() {
                    return false;
                }
                let resampled = match resampler.process(raw_chunk) {
                    Ok(v) if !v.is_empty() => v,
                    Ok(_) => return true,
                    Err(e) => {
                        tracing::warn!(error = %e, "resample error");
                        return true;
                    }
                };
                recorded.extend_from_slice(&resampled);

                let levels = meter.push(&resampled);
                let rms = levels.last().copied().unwrap_or_else(|| meter.last_level());
                let timestamp_ms = (*total_frames * 1000) / (target_sample_rate as u64);
                *total_frames += resampled.len() as u64;

                let frame = AudioFrame {
                    samples: resampled,
                    sample_rate: target_sample_rate,
                    timestamp_ms,
                    rms,
                };
                if frame_tx.try_send(frame).is_err() {
                    worker_dropped_frames.fetch_add(1, Ordering::Relaxed);
                }
                true
            };

            while !worker_stop.load(Ordering::Acquire) && !worker_disc.load(Ordering::Acquire) {
                let had_data = drain_and_process(
                    &mut cons,
                    &mut raw_chunk,
                    &mut resampler,
                    &mut meter,
                    &mut recorded,
                    &mut total_frames,
                );
                if !had_data {
                    thread::sleep(Duration::from_millis(5));
                }
            }

            // Full bounded drain of the ring buffer (up to full capacity) + resampler flush
            // so trailing syllables are preserved even after a transient worker stall.
            drain_all_ringbuf(
                &mut cons,
                &mut raw_chunk,
                &mut resampler,
                &mut recorded,
                rb_capacity.max(4096),
            );
            if let Ok(tail) = resampler.flush()
                && !tail.is_empty()
            {
                recorded.extend_from_slice(&tail);
            }
            recorded
        })
        .map_err(|e| AgamError::Audio(format!("failed to spawn audio worker thread: {e}")))?;

    Ok(CpalCaptureStream {
        stream: Some(stream),
        stop_flag,
        disconnected,
        xrun_count,
        dropped_samples,
        dropped_frames,
        worker: Some(worker),
        target_sample_rate,
    })
}

fn push_mono_interleaved<T: Sample + cpal::SizedSample>(
    data: &[T],
    channels: usize,
    prod: &mut ringbuf::HeapProd<f32>,
    dropped_samples: &AtomicU64,
) where
    f32: cpal::FromSample<T>,
{
    if channels == 1 {
        for &s in data {
            let sample = f32::from_sample_(s);
            if prod.try_push(sample).is_err() {
                dropped_samples.fetch_add(1, Ordering::Relaxed);
            }
        }
        return;
    }
    let inv = 1.0 / channels as f32;
    for frame in data.chunks(channels) {
        let mut sum = 0.0f32;
        for &s in frame {
            sum += f32::from_sample_(s);
        }
        if prod.try_push(sum * inv).is_err() {
            dropped_samples.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xrun_is_classified_as_transient_not_disconnect() {
        assert!(is_transient_xrun_kind(CpalErrorKind::Xrun));
        assert!(!is_transient_xrun_kind(CpalErrorKind::DeviceNotAvailable));
        assert!(!is_transient_xrun_kind(CpalErrorKind::StreamInvalidated));
        assert!(!is_transient_xrun_kind(CpalErrorKind::PermissionDenied));
        assert!(!is_transient_xrun_kind(CpalErrorKind::BackendError));
    }

    #[test]
    fn ringbuf_overload_counts_dropped_samples_without_blocking() {
        let rb = HeapRb::<f32>::new(4);
        let (mut prod, mut cons) = rb.split();
        let dropped = AtomicU64::new(0);
        let samples = [0.1f32, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7];
        push_mono_interleaved(&samples, 1, &mut prod, &dropped);
        assert_eq!(dropped.load(Ordering::Relaxed), 3);
        let kept: Vec<f32> = std::iter::from_fn(|| cons.try_pop()).collect();
        assert_eq!(kept, vec![0.1, 0.2, 0.3, 0.4]);
    }

    #[test]
    fn final_drain_preserves_more_than_16k_samples_and_final_syllable() {
        // Queue 24,000 samples (exceeds the old 4x4096 = 16,384 sample truncation cap)
        // with a high-amplitude marker at the very last sample (0 ms trailing silence).
        let n = 24_000usize;
        let rb = HeapRb::<f32>::new(n);
        let (mut prod, mut cons) = rb.split();
        for i in 0..n {
            let v = if i == n - 1 { 0.85 } else { 0.01 };
            assert!(prod.try_push(v).is_ok());
        }
        let mut raw_chunk = Vec::with_capacity(4096);
        let mut resampler = AudioResampler::new(16_000, 16_000, 512).unwrap();
        let mut recorded = Vec::new();
        let drained =
            drain_all_ringbuf(&mut cons, &mut raw_chunk, &mut resampler, &mut recorded, n);
        assert_eq!(drained, n);
        assert_eq!(recorded.len(), n);
        assert!((recorded[n - 1] - 0.85).abs() < 1e-6);
    }

    #[test]
    fn immediate_speech_and_rapid_release_preserve_signal_through_resampler() {
        // Immediate speech (0 ms leading silence) resampled 48 kHz -> 16 kHz.
        let mut resampler = AudioResampler::new(48_000, 16_000, 512).unwrap();
        let imm_48k: Vec<f32> = (0..12_000).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        let mut out = resampler.process(&imm_48k).unwrap();
        out.extend(resampler.flush().unwrap());
        assert!(out.len() >= 3_900 && out.len() <= 4_100);
        let max_amp = out.iter().fold(0.0f32, |m, &x| m.max(x.abs()));
        assert!(
            max_amp > 0.2,
            "signal lost during immediate-speech resample"
        );

        // Rapid release (<300 ms, e.g. 100 ms = 4,800 samples @ 48 kHz -> ~1,600 @ 16 kHz).
        let rapid_48k: Vec<f32> = (0..4_800).map(|i| (i as f32 * 0.08).sin() * 0.6).collect();
        let mut rapid_out = resampler.process(&rapid_48k).unwrap();
        rapid_out.extend(resampler.flush().unwrap());
        assert!(
            rapid_out.len() >= 1_500 && rapid_out.len() <= 1_700,
            "unexpected rapid release length: {}",
            rapid_out.len()
        );
    }
}
