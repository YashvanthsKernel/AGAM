/// Fixed-duration rolling pre-roll buffer for mono f32 PCM samples.
///
/// Keeps the most recent `capacity` samples so the beginning of an utterance
/// (first syllable) is preserved when recording transitions from arming/idle to active.
#[derive(Debug, Clone)]
pub struct PreRollBuffer {
    buf: Vec<f32>,
    write_pos: usize,
    len: usize,
}

impl PreRollBuffer {
    /// Create a pre-roll buffer holding up to `duration_ms` at `sample_rate`.
    pub fn from_duration(sample_rate: u32, duration_ms: u32) -> Self {
        let capacity = ((sample_rate as u64) * (duration_ms as u64) / 1000) as usize;
        Self::with_capacity(capacity)
    }

    /// Create a pre-roll buffer holding up to `capacity` samples.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            buf: vec![0.0; capacity],
            write_pos: 0,
            len: 0,
        }
    }

    pub fn capacity(&self) -> usize {
        self.buf.len()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Append samples, overwriting the oldest entries when full.
    pub fn push(&mut self, samples: &[f32]) {
        let cap = self.buf.len();
        if cap == 0 || samples.is_empty() {
            return;
        }
        if samples.len() >= cap {
            let tail = &samples[samples.len() - cap..];
            self.buf.copy_from_slice(tail);
            self.write_pos = 0;
            self.len = cap;
            return;
        }
        let first = (cap - self.write_pos).min(samples.len());
        self.buf[self.write_pos..self.write_pos + first].copy_from_slice(&samples[..first]);
        let rem = samples.len() - first;
        if rem > 0 {
            self.buf[..rem].copy_from_slice(&samples[first..]);
        }
        self.write_pos = (self.write_pos + samples.len()) % cap;
        self.len = (self.len + samples.len()).min(cap);
    }

    /// Copy buffered samples in chronological order without clearing.
    pub fn snapshot(&self) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.len);
        self.extend_snapshot(&mut out);
        out
    }

    /// Append buffered samples in chronological order into `dst`.
    pub fn extend_snapshot(&self, dst: &mut Vec<f32>) {
        let cap = self.buf.len();
        if self.len == 0 || cap == 0 {
            return;
        }
        let start = if self.len < cap { 0 } else { self.write_pos };
        let first = (cap - start).min(self.len);
        dst.extend_from_slice(&self.buf[start..start + first]);
        let rem = self.len - first;
        if rem > 0 {
            dst.extend_from_slice(&self.buf[..rem]);
        }
    }

    /// Drain all buffered samples in chronological order and reset the buffer.
    pub fn drain(&mut self) -> Vec<f32> {
        let out = self.snapshot();
        self.clear();
        out
    }

    pub fn clear(&mut self) {
        self.write_pos = 0;
        self.len = 0;
    }
}
