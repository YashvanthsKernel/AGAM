/// Computes 20 ms windowed RMS levels normalized to `0.0..=1.0`, emitting at ~30 Hz.
///
/// Uses a fixed circular ring buffer and running sum-of-squares (periodically recomputed
/// to avoid floating-point drift) for O(1) per-sample cost and zero heap churn.
#[derive(Debug, Clone)]
pub struct RmsMeter {
    window_samples: usize,
    emit_interval_samples: usize,
    ring: Vec<f32>,
    head: usize,
    filled: usize,
    sum_sq: f64,
    emit_count: u64,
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
            ring: vec![0.0; window_samples],
            head: 0,
            filled: 0,
            sum_sq: 0.0,
            emit_count: 0,
            samples_since_emit: 0,
            last_level: 0.0,
        }
    }

    #[inline]
    fn push_sample(&mut self, s: f32) -> Option<f32> {
        let sq = (s as f64) * (s as f64);
        if self.filled < self.window_samples {
            self.ring[self.head] = s;
            self.sum_sq += sq;
            self.filled += 1;
        } else {
            let old = self.ring[self.head] as f64;
            self.ring[self.head] = s;
            self.sum_sq = (self.sum_sq + sq - old * old).max(0.0);
        }
        self.head += 1;
        if self.head == self.window_samples {
            self.head = 0;
        }

        self.samples_since_emit += 1;
        if self.samples_since_emit >= self.emit_interval_samples
            && self.filled >= self.window_samples
        {
            self.samples_since_emit = 0;
            self.emit_count = self.emit_count.wrapping_add(1);
            // Recompute exact sum-of-squares periodically to prevent cumulative float drift.
            if self.emit_count.is_multiple_of(256) {
                self.sum_sq = self.ring.iter().map(|&v| (v as f64) * (v as f64)).sum();
            }
            let rms = (self.sum_sq / self.window_samples as f64).sqrt() as f32;
            let normalized = normalize_rms(rms);
            self.last_level = normalized;
            return Some(normalized);
        }
        None
    }

    /// Feed incoming mono PCM samples and return the latest emitted normalized level without allocating.
    pub fn push_latest(&mut self, samples: &[f32]) -> Option<f32> {
        let mut latest = None;
        for &s in samples {
            if let Some(level) = self.push_sample(s) {
                latest = Some(level);
            }
        }
        latest
    }

    /// Feed incoming mono PCM samples and return any newly emitted normalized levels (`0.0..=1.0`).
    pub fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        let cap = samples.len() / self.emit_interval_samples + 1;
        let mut levels = Vec::with_capacity(cap);
        for &s in samples {
            if let Some(level) = self.push_sample(s) {
                levels.push(level);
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
        self.ring.fill(0.0);
        self.head = 0;
        self.filled = 0;
        self.sum_sq = 0.0;
        self.emit_count = 0;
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
