use agam_core::{AgamError, Result};
use rubato::audioadapter_buffers::direct::SequentialSlice;
use rubato::{
    Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};

/// Streaming mono f32 resampler backed by `rubato::Async` band-limited sinc interpolation.
///
/// Accepts arbitrary-length input chunks and produces resampled mono samples at `output_rate`.
pub struct AudioResampler {
    input_rate: u32,
    output_rate: u32,
    chunk_size: usize,
    resampler: Option<Async<f32>>,
    pending: Vec<f32>,
    output_buf: Vec<f32>,
}

impl AudioResampler {
    /// Create a mono resampler converting `input_rate` Hz -> `output_rate` Hz.
    pub fn new(input_rate: u32, output_rate: u32, chunk_size: usize) -> Result<Self> {
        if input_rate == 0 || output_rate == 0 {
            return Err(AgamError::Audio(
                "resampler input/output sample rates must be > 0".into(),
            ));
        }
        let chunk_size = chunk_size.max(64);
        if input_rate == output_rate {
            return Ok(Self {
                input_rate,
                output_rate,
                chunk_size,
                resampler: None,
                pending: Vec::new(),
                output_buf: Vec::new(),
            });
        }

        let ratio = output_rate as f64 / input_rate as f64;
        let params = SincInterpolationParameters {
            sinc_len: 128,
            f_cutoff: Some(0.92),
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 128,
            window: WindowFunction::BlackmanHarris2,
        };
        let resampler =
            Async::<f32>::new_sinc(ratio, 1.1, &params, chunk_size, 1, FixedAsync::Input)
                .map_err(|e| AgamError::Audio(format!("failed to create rubato resampler: {e}")))?;

        let out_max = resampler.output_frames_max().max(chunk_size * 2);
        Ok(Self {
            input_rate,
            output_rate,
            chunk_size,
            resampler: Some(resampler),
            pending: Vec::with_capacity(chunk_size * 2),
            output_buf: vec![0.0f32; out_max],
        })
    }

    pub fn input_rate(&self) -> u32 {
        self.input_rate
    }

    pub fn output_rate(&self) -> u32 {
        self.output_rate
    }

    /// Push mono input samples and return all newly produced output samples.
    pub fn process(&mut self, input: &[f32]) -> Result<Vec<f32>> {
        let Some(resampler) = self.resampler.as_mut() else {
            return Ok(input.to_vec());
        };
        if input.is_empty() {
            return Ok(Vec::new());
        }
        self.pending.extend_from_slice(input);
        let mut out = Vec::with_capacity(
            ((input.len() as f64 * self.output_rate as f64) / self.input_rate as f64) as usize + 64,
        );

        while self.pending.len() >= resampler.input_frames_next() {
            let need = resampler.input_frames_next();
            let in_adapter = SequentialSlice::new(&self.pending[..need], 1, need)
                .map_err(|e| AgamError::Audio(format!("resampler input adapter error: {e}")))?;
            let out_cap = resampler.output_frames_max();
            if self.output_buf.len() < out_cap {
                self.output_buf.resize(out_cap, 0.0);
            }
            let mut out_adapter =
                SequentialSlice::new_mut(&mut self.output_buf[..out_cap], 1, out_cap).map_err(
                    |e| AgamError::Audio(format!("resampler output adapter error: {e}")),
                )?;

            let (consumed, produced) = resampler
                .process_into_buffer(&in_adapter, &mut out_adapter, None)
                .map_err(|e| AgamError::Audio(format!("rubato process failed: {e}")))?;

            out.extend_from_slice(&self.output_buf[..produced]);
            self.pending.drain(..consumed);
        }

        Ok(out)
    }

    /// Zero-pad and flush any trailing pending samples at end-of-stream.
    pub fn flush(&mut self) -> Result<Vec<f32>> {
        let Some(resampler) = self.resampler.as_mut() else {
            return Ok(Vec::new());
        };
        if self.pending.is_empty() {
            return Ok(Vec::new());
        }
        let orig_len = self.pending.len();
        let need = resampler.input_frames_next();
        if orig_len < need {
            self.pending.resize(need, 0.0);
        }
        let in_adapter = SequentialSlice::new(&self.pending[..need], 1, need)
            .map_err(|e| AgamError::Audio(format!("resampler flush input error: {e}")))?;
        let out_cap = resampler.output_frames_max();
        if self.output_buf.len() < out_cap {
            self.output_buf.resize(out_cap, 0.0);
        }
        let mut out_adapter = SequentialSlice::new_mut(&mut self.output_buf[..out_cap], 1, out_cap)
            .map_err(|e| AgamError::Audio(format!("resampler flush output error: {e}")))?;
        let (_, produced) = resampler
            .process_into_buffer(&in_adapter, &mut out_adapter, None)
            .map_err(|e| AgamError::Audio(format!("rubato flush failed: {e}")))?;

        let expected =
            ((orig_len as f64 * self.output_rate as f64) / self.input_rate as f64).ceil() as usize;
        let keep = produced.min(expected);
        let tail = self.output_buf[..keep].to_vec();
        self.pending.clear();
        resampler.reset();
        Ok(tail)
    }

    pub fn reset(&mut self) {
        self.pending.clear();
        if let Some(resampler) = self.resampler.as_mut() {
            resampler.reset();
        }
    }

    pub fn chunk_size(&self) -> usize {
        self.chunk_size
    }
}

/// Convenience one-shot resample helper for offline buffers.
pub fn resample_mono(input: &[f32], input_rate: u32, output_rate: u32) -> Result<Vec<f32>> {
    if input.is_empty() || input_rate == output_rate {
        return Ok(input.to_vec());
    }
    let mut r = AudioResampler::new(input_rate, output_rate, 1024)?;
    let mut out = r.process(input)?;
    out.extend(r.flush()?);
    Ok(out)
}
