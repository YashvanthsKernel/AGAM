use agam_core::Result;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

/// A contiguous chunk of mono PCM audio samples normalized to [-1.0, 1.0].
#[derive(Debug, Clone)]
pub struct AudioFrame {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub timestamp_ms: u64,
    pub rms: f32,
}

impl AudioFrame {
    pub fn compute_rms(samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
        (sum_sq / samples.len() as f32).sqrt()
    }
}

/// Metadata describing an audio input or loopback device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub sample_rate: u32,
    pub channels: u16,
}

/// Encoded audio payload (e.g., WAV, Opus, FLAC) ready for upload or persistence.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncodedAudio {
    pub mime_type: String,
    pub sample_rate: u32,
    pub duration_ms: u64,
    pub bytes: Vec<u8>,
}

/// Decision produced by a Voice Activity Detector on an audio frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VadDecision {
    pub is_speech: bool,
    pub probability: f32,
    pub energy_rms: f32,
}

/// Handle to an active microphone capture stream.
pub trait AudioCaptureStream: Send {
    fn stop(&mut self) -> Result<Vec<f32>>;
    fn sample_rate(&self) -> u32;
}

/// Microphone audio capture abstraction.
pub trait AudioCapture: Send + Sync {
    fn list_input_devices(&self) -> Result<Vec<AudioDeviceInfo>>;
    fn start(
        &self,
        device_id: Option<&str>,
        target_sample_rate: u32,
        pre_roll_ms: u32,
        frame_tx: mpsc::Sender<AudioFrame>,
    ) -> Result<Box<dyn AudioCaptureStream>>;
}

/// System/loopback audio capture abstraction for meeting recording.
pub trait LoopbackCapture: Send + Sync {
    fn is_available(&self) -> bool;
    fn start(
        &self,
        target_sample_rate: u32,
        frame_tx: mpsc::Sender<AudioFrame>,
    ) -> Result<Box<dyn AudioCaptureStream>>;
}

/// Streaming Voice Activity Detector.
pub trait Vad: Send {
    fn process(&mut self, frame: &[f32], sample_rate: u32) -> Result<VadDecision>;
    fn reset(&mut self);
}
