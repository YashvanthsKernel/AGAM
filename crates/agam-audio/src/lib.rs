pub mod capture;
pub mod codec;
pub mod loopback;
pub mod meter;
pub mod preroll;
pub mod resample;
pub mod vad;

pub use capture::{CpalCapture, CpalCaptureStream};
#[cfg(feature = "opus")]
pub use codec::{decode_opus, encode_opus};
pub use codec::{decode_wav, encode_wav};
pub use loopback::SystemLoopbackCapture;
pub use meter::{RmsMeter, normalize_rms};
pub use preroll::PreRollBuffer;
pub use resample::{AudioResampler, resample_mono};
#[cfg(feature = "silero-vad")]
pub use vad::SileroVad;
pub use vad::{EnergyZcrVad, VadFramer, trim_silence_with_padding};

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn sine(freq: f32, sr: u32, duration_ms: u32, amp: f32) -> Vec<f32> {
        let n = (sr as u64 * duration_ms as u64 / 1000) as usize;
        (0..n)
            .map(|i| amp * (TAU * freq * i as f32 / sr as f32).sin())
            .collect()
    }

    #[test]
    fn preroll_keeps_latest_samples_in_order() {
        let mut pr = PreRollBuffer::from_duration(16_000, 300);
        assert_eq!(pr.capacity(), 4800);
        assert!(pr.is_empty());

        let first: Vec<f32> = (0..3000).map(|i| i as f32).collect();
        pr.push(&first);
        assert_eq!(pr.len(), 3000);

        let second: Vec<f32> = (3000..6000).map(|i| i as f32).collect();
        pr.push(&second);
        assert_eq!(pr.len(), 4800);

        let snap = pr.drain();
        assert_eq!(snap.len(), 4800);
        assert_eq!(snap[0], 1200.0);
        assert_eq!(*snap.last().unwrap(), 5999.0);
        assert!(pr.is_empty());
    }

    #[test]
    fn rms_meter_emits_normalized_levels_at_30hz() {
        let mut meter = RmsMeter::new(16_000);
        assert_eq!(meter.window_samples(), 320); // 20 ms at 16 kHz

        let silence = vec![0.0f32; 16_000];
        let silent_levels = meter.push(&silence);
        assert!(
            (28..=32).contains(&silent_levels.len()),
            "got {}",
            silent_levels.len()
        );
        assert!(silent_levels.iter().all(|&v| v == 0.0));

        meter.reset();
        let loud = sine(440.0, 16_000, 500, 0.5);
        let levels = meter.push(&loud);
        assert!(!levels.is_empty());
        assert!(levels.iter().all(|&v| (0.0..=1.0).contains(&v) && v > 0.7));

        // Zero-alloc push_latest matches push().last().
        let mut m2 = RmsMeter::new(16_000);
        let latest = m2.push_latest(&loud);
        assert_eq!(latest, levels.last().copied());
    }

    #[test]
    fn vad_framer_emits_exact_fixed_size_windows() {
        let mut framer = VadFramer::new(320);
        let mut seen = Vec::new();
        framer.push(&vec![1.0; 100], |f| seen.push(f.len()));
        framer.push(&vec![2.0; 540], |f| seen.push(f.len()));
        framer.push(&vec![3.0; 320], |f| seen.push(f.len()));
        assert_eq!(seen, vec![320, 320, 320]);
    }

    #[test]
    fn resampler_48k_to_16k_preserves_duration_and_frequency() {
        let input = sine(440.0, 48_000, 500, 0.6);
        let output = resample_mono(&input, 48_000, 16_000).expect("resample");
        let expected_len = 8_000usize;
        assert!(
            (output.len() as isize - expected_len as isize).abs() <= 200,
            "got len {}, expected ~{}",
            output.len(),
            expected_len
        );
        let rms = AudioFrame::compute_rms(&output[500..output.len() - 500]);
        assert!(rms > 0.35 && rms < 0.5, "unexpected rms {rms}");
    }

    #[test]
    fn energy_zcr_vad_distinguishes_speech_like_tone_from_silence_and_hiss() {
        let mut vad = EnergyZcrVad::default();
        let frame_len = 320; // 20 ms @ 16 kHz

        // Warm up on silence.
        let silence = vec![0.0f32; frame_len];
        for _ in 0..5 {
            let d = vad.process(&silence, 16_000).unwrap();
            assert!(!d.is_speech);
        }

        // Speech-like voiced signal (220 Hz modulated).
        let voiced = sine(220.0, 16_000, 20, 0.25);
        let d_speech = vad.process(&voiced, 16_000).unwrap();
        assert!(d_speech.is_speech, "expected speech, got {d_speech:?}");
        assert!(d_speech.probability > 0.5);

        // High-frequency Nyquist-alternating hiss (ZCR = 1.0) should be rejected after reset.
        vad.reset();
        let hiss: Vec<f32> = (0..frame_len)
            .map(|i| if i % 2 == 0 { 0.2 } else { -0.2 })
            .collect();
        let d_hiss = vad.process(&hiss, 16_000).unwrap();
        assert!(!d_hiss.is_speech, "expected hiss rejected, got {d_hiss:?}");
    }

    #[test]
    fn wav_encode_decode_roundtrip() {
        let orig = sine(440.0, 16_000, 250, 0.5);
        let encoded = encode_wav(&orig, 16_000).expect("encode");
        assert_eq!(encoded.mime_type, "audio/wav");
        assert_eq!(encoded.sample_rate, 16_000);
        assert_eq!(encoded.duration_ms, 250);

        let (decoded, sr) = decode_wav(&encoded.bytes).expect("decode");
        assert_eq!(sr, 16_000);
        assert_eq!(decoded.len(), orig.len());
        let max_err = orig
            .iter()
            .zip(decoded.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(max_err < 1e-3, "max wav quantization error {max_err}");
    }

    #[test]
    fn synthetic_fixture_wavs_decode_and_match_vad() {
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("tests")
            .join("fixtures");
        let sil = std::fs::read(fixtures.join("silence_1s.wav")).expect("silence fixture");
        let (sil_pcm, sil_sr) = decode_wav(&sil).expect("decode silence");
        assert_eq!(sil_sr, 16_000);
        assert_eq!(sil_pcm.len(), 16_000);

        let sp = std::fs::read(fixtures.join("speech_envelope_2s.wav")).expect("speech fixture");
        let (sp_pcm, sp_sr) = decode_wav(&sp).expect("decode speech");
        assert_eq!(sp_sr, 16_000);
        assert_eq!(sp_pcm.len(), 32_000);

        let mut vad = EnergyZcrVad::default();
        let any_sil_speech = sil_pcm
            .as_chunks::<320>()
            .0
            .iter()
            .any(|c| vad.process(c, 16_000).unwrap().is_speech);
        assert!(!any_sil_speech, "silence fixture must not trigger VAD");

        vad.reset();
        let speech_frames = sp_pcm
            .as_chunks::<320>()
            .0
            .iter()
            .filter(|c| vad.process(c.as_slice(), 16_000).unwrap().is_speech)
            .count();
        assert!(
            speech_frames >= 20,
            "expected >=20 speech frames, got {speech_frames}"
        );
    }

    #[cfg(feature = "opus")]
    #[test]
    fn opus_encode_decode_roundtrip() {
        let orig = sine(440.0, 16_000, 200, 0.4);
        let encoded = encode_opus(&orig, 16_000).expect("opus encode");
        assert!(!encoded.bytes.is_empty());
        let decoded = decode_opus(&encoded).expect("opus decode");
        assert_eq!(decoded.len(), orig.len());
    }
}
