use agam_core::Result;

use crate::{AudioFrame, Vad, VadDecision};

/// Zero-dependency adaptive energy + zero-crossing-rate (ZCR) Voice Activity Detector.
///
/// Tracks a slow-moving ambient noise floor during non-speech frames and uses a
/// voice-band ZCR gate to distinguish speech-like signals from broadband hiss or DC hum.
#[derive(Debug, Clone)]
pub struct EnergyZcrVad {
    noise_floor_rms: f32,
    min_energy_threshold: f32,
    snr_ratio: f32,
    max_zcr: f32,
    min_zcr: f32,
    hangover_frames: u32,
    hangover_remaining: u32,
    initialized: bool,
}

impl Default for EnergyZcrVad {
    fn default() -> Self {
        Self {
            noise_floor_rms: 0.002,
            min_energy_threshold: 0.012,
            snr_ratio: 3.0,
            min_zcr: 0.005,
            max_zcr: 0.45,
            hangover_frames: 6,
            hangover_remaining: 0,
            initialized: false,
        }
    }
}

impl EnergyZcrVad {
    pub fn new(min_energy_threshold: f32, snr_ratio: f32, hangover_frames: u32) -> Self {
        Self {
            min_energy_threshold,
            snr_ratio,
            hangover_frames,
            ..Self::default()
        }
    }

    pub fn noise_floor(&self) -> f32 {
        self.noise_floor_rms
    }

    pub fn compute_zcr(samples: &[f32]) -> f32 {
        if samples.len() < 2 {
            return 0.0;
        }
        let mut crossings = 0usize;
        for w in samples.windows(2) {
            if (w[0] >= 0.0) != (w[1] >= 0.0) {
                crossings += 1;
            }
        }
        crossings as f32 / (samples.len() - 1) as f32
    }
}

impl Vad for EnergyZcrVad {
    fn process(&mut self, frame: &[f32], _sample_rate: u32) -> Result<VadDecision> {
        let rms = AudioFrame::compute_rms(frame);
        let zcr = Self::compute_zcr(frame);

        if !self.initialized && !frame.is_empty() {
            // Clamp initial floor so a loud first frame doesn't blind the detector.
            self.noise_floor_rms = rms.clamp(0.0005, self.min_energy_threshold * 0.5);
            self.initialized = true;
        }

        let dynamic_threshold =
            (self.noise_floor_rms * self.snr_ratio).max(self.min_energy_threshold);
        let energy_ok = rms >= dynamic_threshold;
        let zcr_ok = zcr >= self.min_zcr && zcr <= self.max_zcr;
        let raw_speech = energy_ok && zcr_ok;

        let is_speech = if raw_speech {
            self.hangover_remaining = self.hangover_frames;
            true
        } else if self.hangover_remaining > 0 {
            self.hangover_remaining -= 1;
            true
        } else {
            // Adapt noise floor slowly downward / upward on quiet frames only.
            let alpha = if rms < self.noise_floor_rms {
                0.2
            } else {
                0.03
            };
            self.noise_floor_rms = (1.0 - alpha) * self.noise_floor_rms + alpha * rms.max(0.0005);
            false
        };

        let ratio = rms / dynamic_threshold.max(1e-6);
        let probability = if zcr_ok {
            (1.0 / (1.0 + (-2.5 * (ratio - 1.0)).exp())).clamp(0.0, 1.0)
        } else {
            (ratio * 0.15).clamp(0.0, 0.35)
        };

        Ok(VadDecision {
            is_speech,
            probability,
            energy_rms: rms,
        })
    }

    fn reset(&mut self) {
        self.noise_floor_rms = 0.002;
        self.hangover_remaining = 0;
        self.initialized = false;
    }
}

/// Optional Silero VAD v5 ONNX Runtime wrapper (`silero-vad` feature).
///
/// Expects `silero_vad.onnx` (v5) at the path supplied to `from_model_path`.
/// Does not download anything at build or runtime.
#[cfg(feature = "silero-vad")]
pub struct SileroVad {
    session: ort::session::Session,
    state: Vec<f32>,
    threshold: f32,
}

#[cfg(feature = "silero-vad")]
impl SileroVad {
    /// Silero VAD v5 expects 512-sample chunks at 16 kHz (32 ms) or 256 at 8 kHz.
    pub const CHUNK_SAMPLES_16K: usize = 512;
    const STATE_LEN: usize = 2 * 1 * 128;

    pub fn from_model_path(path: impl AsRef<std::path::Path>, threshold: f32) -> Result<Self> {
        let env = ort::init()
            .build()
            .map_err(|e| agam_core::AgamError::Audio(format!("ort environment failed: {e}")))?;
        let session = ort::session::Session::builder(&env)
            .map_err(|e| agam_core::AgamError::Audio(format!("ort builder failed: {e}")))?
            .commit_from_file(path.as_ref())
            .map_err(|e| agam_core::AgamError::Audio(format!("silero load failed: {e}")))?;
        Ok(Self {
            session,
            state: vec![0.0f32; Self::STATE_LEN],
            threshold,
        })
    }
}

#[cfg(feature = "silero-vad")]
impl Vad for SileroVad {
    fn process(&mut self, frame: &[f32], sample_rate: u32) -> Result<VadDecision> {
        use ort::value::Tensor;

        let rms = AudioFrame::compute_rms(frame);
        let chunk_len = if sample_rate == 8_000 {
            256
        } else {
            Self::CHUNK_SAMPLES_16K
        };
        let mut padded = vec![0.0f32; chunk_len];
        let copy_len = frame.len().min(chunk_len);
        padded[..copy_len].copy_from_slice(&frame[..copy_len]);

        let input_tensor = Tensor::from_array(([1usize, chunk_len], padded))
            .map_err(|e| agam_core::AgamError::Audio(format!("silero input tensor failed: {e}")))?;
        let state_tensor = Tensor::from_array(([2usize, 1usize, 128usize], self.state.clone()))
            .map_err(|e| agam_core::AgamError::Audio(format!("silero state tensor failed: {e}")))?;
        let sr_tensor = Tensor::from_array(([1usize], vec![sample_rate as i64]))
            .map_err(|e| agam_core::AgamError::Audio(format!("silero sr tensor failed: {e}")))?;

        let outputs = self
            .session
            .run(ort::inputs![
                "input" => input_tensor,
                "state" => state_tensor,
                "sr" => sr_tensor
            ])
            .map_err(|e| agam_core::AgamError::Audio(format!("silero run failed: {e}")))?;

        let (_, prob_data) = outputs["output"].try_extract_tensor::<f32>().map_err(|e| {
            agam_core::AgamError::Audio(format!("silero output extract failed: {e}"))
        })?;
        let probability = prob_data.first().copied().unwrap_or(0.0).clamp(0.0, 1.0);

        if let Ok((_, next_state)) = outputs["stateN"].try_extract_tensor::<f32>()
            && next_state.len() == Self::STATE_LEN
        {
            self.state.copy_from_slice(next_state);
        }

        Ok(VadDecision {
            is_speech: probability >= self.threshold,
            probability,
            energy_rms: rms,
        })
    }

    fn reset(&mut self) {
        self.state.fill(0.0);
    }
}
