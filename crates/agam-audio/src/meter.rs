/// Computes 20 ms windowed RMS levels normalized to `0.0..=1.0`, emitting at ~30 Hz.
#[derive(Debug, Clone)]
pub struct RmsMeter {
    window_samples: usize,
    emit_interval_samples: usize,
    pending: Vec<f32>,
    samples_since_emit: usize,
    last_level: f32,
}

impl RmsMeter {
    /// Create a meter using a 20 ms RMS window emitting at ~30 Hz (every ~33 ms).
    pub fn new(sample_rate: u32) -> Self {
        let window_samples = ((sample_rate as u64) * 20 / 1000).max(1) as usize;
        let emit_interval_samples = ((sample_rate as u64) / 30).max(1) as usize;
        Self {
            window_samples,
            emit_interval_samples,
            pending: Vec::with_capacity(window_samples * 2),
            samples_since_emit: 0,
            last_level: 0.0,
        }
    }

    /// Feed incoming mono PCM samples and return any newly emitted normalized levels (`0.0..=1.0`).
    pub fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        let mut levels = Vec::new();
        for &s in samples {
            self.pending.push(s);
            if self.pending.len() > self.window_samples {
                let excess = self.pending.len() - self.window_samples;
                self.pending.drain(..excess);
            }
            self.samples_since_emit += 1;
            if self.samples_since_emit >= self.emit_interval_samples
                && self.pending.len() >= self.window_samples
            {
                self.samples_since_emit = 0;
                let rms = crate::AudioFrame::compute_rms(&self.pending);
                let normalized = normalize_rms(rms);
                self.last_level = normalized;
                levels.push(normalized);
            }
        }
        levels
    }

    /// Most recently emitted normalized level.
    pub fn last_level(&self) -> f32 {
        self.last_level
    }

    pub fn window_samples(&self) -> usize {
        self.window_samples
    }

    pub fn emit_interval_samples(&self) -> usize {
        self.emit_interval_samples
    }

    pub fn reset(&mut self) {
        self.pending.clear();
        self.samples_since_emit = 0;
        self.last_level = 0.0;
    }
}

/// Map linear RMS amplitude (`0.0..`) to a perceptual `0.0..=1.0` meter scale (-60 dBFS to 0 dBFS).
pub fn normalize_rms(rms: f32) -> f32 {
    if rms <= 1e-6 {
        return 0.0;
    }
    let db = 20.0 * rms.log10();
    ((db + 60.0) / 60.0).clamp(0.0, 1.0)
}
