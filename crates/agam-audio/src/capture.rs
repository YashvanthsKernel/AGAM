use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use agam_core::{AgamError, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    Device, Error as CpalError, FromSample, Sample, SampleFormat, Stream, StreamConfig,
    SupportedStreamConfig,
};
use ringbuf::HeapRb;
use ringbuf::traits::{Consumer, Producer, Split};
use tokio::sync::mpsc;

use crate::meter::RmsMeter;
use crate::preroll::PreRollBuffer;
use crate::resample::AudioResampler;
use crate::{AudioCapture, AudioCaptureStream, AudioDeviceInfo, AudioFrame};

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
    worker: Option<JoinHandle<Vec<f32>>>,
    target_sample_rate: u32,
}

impl CpalCaptureStream {
    /// Returns `true` if the underlying audio device reported a hot-plug/stream error.
    pub fn is_disconnected(&self) -> bool {
        self.disconnected.load(Ordering::Acquire)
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

    let err_disconnected = Arc::clone(&disconnected);
    let err_fn = move |err: CpalError| {
        tracing::warn!(stream = label, error = %err, "audio stream error / hot-plug event");
        err_disconnected.store(true, Ordering::Release);
    };

    let stream = match sample_format {
        SampleFormat::F32 => device.build_input_stream(
            config,
            move |data: &[f32], _| push_mono_interleaved(data, channels, &mut prod),
            err_fn,
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            config,
            move |data: &[i16], _| push_mono_interleaved(data, channels, &mut prod),
            err_fn,
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            config,
            move |data: &[u16], _| push_mono_interleaved(data, channels, &mut prod),
            err_fn,
            None,
        ),
        SampleFormat::I32 => device.build_input_stream(
            config,
            move |data: &[i32], _| push_mono_interleaved(data, channels, &mut prod),
            err_fn,
            None,
        ),
        SampleFormat::I8 => device.build_input_stream(
            config,
            move |data: &[i8], _| push_mono_interleaved(data, channels, &mut prod),
            err_fn,
            None,
        ),
        SampleFormat::U8 => device.build_input_stream(
            config,
            move |data: &[u8], _| push_mono_interleaved(data, channels, &mut prod),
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
    let worker = thread::Builder::new()
        .name(format!("agam-audio-{label}"))
        .spawn(move || {
            let mut resampler = AudioResampler::new(input_rate, target_sample_rate, 512)
                .expect("valid sample rates for resampler");
            let mut pre_roll = PreRollBuffer::from_duration(target_sample_rate, pre_roll_ms);
            let mut meter = RmsMeter::new(target_sample_rate);
            let mut raw_chunk = Vec::with_capacity(2048);
            let mut recorded = Vec::with_capacity((target_sample_rate as usize) * 10);
            let mut total_frames: u64 = 0;

            let drain_and_process = |cons: &mut ringbuf::HeapCons<f32>,
                                     raw_chunk: &mut Vec<f32>,
                                     resampler: &mut AudioResampler,
                                     pre_roll: &mut PreRollBuffer,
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
                    return;
                }
                let resampled = match resampler.process(raw_chunk) {
                    Ok(v) if !v.is_empty() => v,
                    Ok(_) => return,
                    Err(e) => {
                        tracing::warn!(error = %e, "resample error");
                        return;
                    }
                };
                pre_roll.push(&resampled);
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
                let _ = frame_tx.try_send(frame);
            };

            while !worker_stop.load(Ordering::Acquire) && !worker_disc.load(Ordering::Acquire) {
                drain_and_process(
                    &mut cons,
                    &mut raw_chunk,
                    &mut resampler,
                    &mut pre_roll,
                    &mut meter,
                    &mut recorded,
                    &mut total_frames,
                );
                thread::sleep(Duration::from_millis(5));
            }

            // Final drain + resampler flush after stop.
            for _ in 0..4 {
                drain_and_process(
                    &mut cons,
                    &mut raw_chunk,
                    &mut resampler,
                    &mut pre_roll,
                    &mut meter,
                    &mut recorded,
                    &mut total_frames,
                );
            }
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
        worker: Some(worker),
        target_sample_rate,
    })
}

fn push_mono_interleaved<T: Sample + cpal::SizedSample>(
    data: &[T],
    channels: usize,
    prod: &mut ringbuf::HeapProd<f32>,
) where
    f32: cpal::FromSample<T>,
{
    if channels == 1 {
        for &s in data {
            let sample = f32::from_sample_(s);
            let _ = prod.try_push(sample);
        }
        return;
    }
    let inv = 1.0 / channels as f32;
    for frame in data.chunks(channels) {
        let mut sum = 0.0f32;
        for &s in frame {
            sum += f32::from_sample_(s);
        }
        let _ = prod.try_push(sum * inv);
    }
}
