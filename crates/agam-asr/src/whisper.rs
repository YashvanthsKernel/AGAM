use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use agam_core::{AgamError, Result};
use async_trait::async_trait;
use tokio::sync::mpsc;
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

use crate::{
    AsrCaps, AsrOptions, BackendId, SpeechEngine, StreamingSession, Transcript, TranscriptSegment,
};

/// Choose a physical-core-friendly default thread count for CPU Whisper inference
/// so laptops are not oversubscribed by hyperthreaded logical core counts.
pub fn default_whisper_threads() -> i32 {
    let logical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    (logical / 2).clamp(2, 8) as i32
}

/// Optional tuning overrides for `whisper.cpp` [`FullParams`].
///
/// Defaults keep `audio_ctx: None` (whisper.cpp's safe `1500` window), `single_segment: false`,
/// and `no_timestamps: false` (required by `whisper.cpp` for accurate multi-window `>30s`
/// seek advancement), while enabling proven zero-regression guards (`no_context: true`,
/// `suppress_nst: true`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WhisperParamsConfig {
    /// Override encoder audio context length (e.g. `256`, `384`, `512`, `768`, `1500`).
    pub audio_ctx: Option<i32>,
    pub single_segment: bool,
    pub no_context: bool,
    pub no_timestamps: bool,
    pub suppress_nst: bool,
}

impl Default for WhisperParamsConfig {
    fn default() -> Self {
        Self {
            audio_ctx: None,
            single_segment: false,
            no_context: true,
            no_timestamps: false,
            suppress_nst: true,
        }
    }
}

/// Trim leading/trailing non-speech using the same adaptive energy + ZCR thresholds as
/// `agam-audio::EnergyZcrVad`, keeping `150 ms` head padding and `200 ms` tail padding.
/// Returns `None` when the clip contains no speech frames (safe to short-circuit to `""`).
pub(crate) fn trim_silence_with_padding(samples: &[f32], sample_rate: u32) -> Option<Vec<f32>> {
    let frame_len = (sample_rate as usize * 20) / 1000;
    if frame_len == 0 || samples.is_empty() {
        return None;
    }

    let mut noise_floor_rms = 0.002_f32;
    let min_energy_threshold = 0.012_f32;
    let snr_ratio = 3.0_f32;
    let min_zcr = 0.005_f32;
    let max_zcr = 0.45_f32;
    let hangover_frames = 6_u32;
    let mut hangover_remaining = 0_u32;
    let mut initialized = false;

    let mut first: Option<usize> = None;
    let mut last: usize = 0;

    for (idx, chunk) in samples.chunks(frame_len).enumerate() {
        let sum_sq: f32 = chunk.iter().map(|s| s * s).sum();
        let rms = (sum_sq / chunk.len() as f32).sqrt();
        let zcr = if chunk.len() < 2 {
            0.0
        } else {
            let crossings = chunk
                .windows(2)
                .filter(|w| (w[0] >= 0.0) != (w[1] >= 0.0))
                .count();
            crossings as f32 / (chunk.len() - 1) as f32
        };

        if !initialized {
            noise_floor_rms = rms.clamp(0.0005, min_energy_threshold * 0.5);
            initialized = true;
        }

        let dynamic_threshold = (noise_floor_rms * snr_ratio).max(min_energy_threshold);
        let raw_speech = rms >= dynamic_threshold && (min_zcr..=max_zcr).contains(&zcr);

        let is_speech = if raw_speech {
            hangover_remaining = hangover_frames;
            true
        } else if hangover_remaining > 0 {
            hangover_remaining -= 1;
            true
        } else {
            let alpha = if rms < noise_floor_rms { 0.2 } else { 0.03 };
            noise_floor_rms = (1.0 - alpha) * noise_floor_rms + alpha * rms.max(0.0005);
            false
        };

        if is_speech {
            if first.is_none() {
                first = Some(idx);
            }
            last = idx;
        }
    }

    let first_idx = first?;
    let head_pad = (sample_rate as usize * 150) / 1000;
    let tail_pad = (sample_rate as usize * 200) / 1000;
    let start = (first_idx * frame_len).saturating_sub(head_pad);
    let end = (((last + 1) * frame_len) + tail_pad).min(samples.len());
    Some(samples[start..end].to_vec())
}

/// Local Whisper backend powered by `whisper-rs` (`whisper.cpp`).
///
/// Supports `initial_prompt` hotword biasing, automatic language detection,
/// timestamped segments, energy/ZCR silence trimming with short-circuit,
/// and lazy unload to release model weights when idle.
pub struct WhisperEngine {
    id: BackendId,
    model_path: PathBuf,
    use_gpu: bool,
    n_threads: i32,
    params_cfg: WhisperParamsConfig,
    vad_trim: bool,
    suppress_blank: bool,
    ctx: Arc<Mutex<Option<(WhisperContext, WhisperState)>>>,
}

impl WhisperEngine {
    pub fn new(id: impl Into<BackendId>, model_path: impl Into<PathBuf>, use_gpu: bool) -> Self {
        Self {
            id: id.into(),
            model_path: model_path.into(),
            use_gpu,
            n_threads: default_whisper_threads(),
            params_cfg: WhisperParamsConfig::default(),
            vad_trim: true,
            suppress_blank: true,
            ctx: Arc::new(Mutex::new(None)),
        }
    }

    pub fn with_threads(mut self, n_threads: i32) -> Self {
        self.n_threads = n_threads.max(1);
        self
    }

    pub fn with_params_config(mut self, params_cfg: WhisperParamsConfig) -> Self {
        self.params_cfg = params_cfg;
        self
    }

    /// Enable or disable leading/trailing silence trimming (`150 ms` head / `200 ms` tail)
    /// and pure-silence short-circuiting prior to loading the model or invoking Whisper.
    pub fn with_vad_trim(mut self, vad_trim: bool) -> Self {
        self.vad_trim = vad_trim;
        self
    }

    /// Enable or disable `whisper.cpp`'s `suppress_blank` decoder option.
    pub fn with_suppress_blank(mut self, suppress_blank: bool) -> Self {
        self.suppress_blank = suppress_blank;
        self
    }

    /// Explicitly load model weights into memory and return cold-load latency in milliseconds.
    pub fn preload(&self) -> Result<u64> {
        let started = Instant::now();
        self.ensure_loaded()?;
        Ok(started.elapsed().as_millis() as u64)
    }

    pub fn model_path(&self) -> &Path {
        &self.model_path
    }

    fn ensure_loaded(&self) -> Result<()> {
        Self::ensure_loaded_into(&self.ctx, &self.model_path, self.use_gpu)
    }

    fn ensure_loaded_into(
        ctx_arc: &Arc<Mutex<Option<(WhisperContext, WhisperState)>>>,
        model_path: &Path,
        use_gpu: bool,
    ) -> Result<()> {
        let mut guard = ctx_arc
            .lock()
            .map_err(|_| AgamError::Asr("whisper context lock poisoned".into()))?;
        if guard.is_some() {
            return Ok(());
        }
        if !model_path.exists() {
            return Err(AgamError::Asr(format!(
                "whisper model file not found: {}",
                model_path.display()
            )));
        }
        let mut params = WhisperContextParameters::default();
        params.use_gpu(use_gpu);
        let ctx = WhisperContext::new_with_params(model_path, params)
            .map_err(|e| AgamError::Asr(format!("failed to load whisper model: {e}")))?;
        let state = ctx
            .create_state()
            .map_err(|e| AgamError::Asr(format!("whisper create_state failed: {e}")))?;
        *guard = Some((ctx, state));
        Ok(())
    }
}

#[async_trait]
impl SpeechEngine for WhisperEngine {
    fn id(&self) -> BackendId {
        self.id.clone()
    }

    fn capabilities(&self) -> AsrCaps {
        AsrCaps {
            streaming: false,
            local: true,
            gpu_accelerated: self.use_gpu && cfg!(feature = "asr-whisper-cuda"),
            timestamps: true,
            supported_languages: vec!["mul".into()],
        }
    }

    async fn is_available(&self) -> bool {
        self.model_path.exists()
    }

    async fn transcribe(
        &self,
        samples: &[f32],
        sample_rate: u32,
        opts: &AsrOptions,
    ) -> Result<Transcript> {
        self.transcribe_cancellable(samples, sample_rate, opts, Arc::new(AtomicBool::new(false)))
            .await
    }

    async fn transcribe_cancellable(
        &self,
        samples: &[f32],
        sample_rate: u32,
        opts: &AsrOptions,
        cancel: Arc<AtomicBool>,
    ) -> Result<Transcript> {
        if sample_rate != 16_000 {
            return Err(AgamError::Asr(format!(
                "whisper expects 16000 Hz mono PCM, got {sample_rate} Hz"
            )));
        }
        if cancel.load(Ordering::Acquire) {
            return Err(AgamError::Cancelled);
        }

        let orig_duration_ms = (samples.len() as u64 * 1000) / u64::from(sample_rate);
        let pcm = if self.vad_trim {
            match trim_silence_with_padding(samples, sample_rate) {
                Some(trimmed) => trimmed,
                None => {
                    return Ok(Transcript {
                        text: String::new(),
                        language: opts.language.clone(),
                        duration_ms: orig_duration_ms,
                        latency_ms: 0,
                        engine: self.id.clone(),
                        segments: Vec::new(),
                    });
                }
            }
        } else {
            samples.to_vec()
        };

        let ctx_arc = Arc::clone(&self.ctx);
        let model_path = self.model_path.clone();
        let use_gpu = self.use_gpu;
        let engine_id = self.id.clone();
        let language = opts.language.clone();
        let initial_prompt = match (&opts.initial_prompt, opts.hotwords.is_empty()) {
            (Some(p), true) => Some(p.clone()),
            (None, false) => Some(opts.hotwords.join(", ")),
            (Some(p), false) => Some(format!("{p} {}", opts.hotwords.join(", "))),
            (None, true) => None,
        };
        let enable_timestamps = opts.enable_timestamps;
        let n_threads = self.n_threads;
        let params_cfg = self.params_cfg;
        let suppress_blank = self.suppress_blank;

        tokio::task::spawn_blocking(move || -> Result<Transcript> {
            // Load weights and cached WhisperState on the blocking pool (never block Tokio workers).
            Self::ensure_loaded_into(&ctx_arc, &model_path, use_gpu)?;
            let started = Instant::now();
            let mut guard = ctx_arc
                .lock()
                .map_err(|_| AgamError::Asr("whisper context lock poisoned".into()))?;
            let (_ctx, state) = guard
                .as_mut()
                .ok_or_else(|| AgamError::Asr("whisper model not loaded".into()))?;

            let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
            params.set_n_threads(n_threads);
            if let Some(audio_ctx) = params_cfg.audio_ctx {
                params.set_audio_ctx(audio_ctx);
            }
            if params_cfg.single_segment {
                params.set_single_segment(true);
            }
            params.set_no_context(params_cfg.no_context);
            // Keep timestamps enabled in whisper.cpp by default even when callers omit them from
            // the returned Transcript; `no_timestamps = true` breaks multi-window (>30s) seeking.
            params.set_no_timestamps(params_cfg.no_timestamps);
            params.set_suppress_blank(suppress_blank);
            params.set_suppress_nst(params_cfg.suppress_nst);
            params.set_print_special(false);
            params.set_print_progress(false);
            params.set_print_realtime(false);
            params.set_print_timestamps(false);
            params.set_language(language.as_deref());
            // Use raw abort trampoline over `Arc<AtomicBool>` (guaranteed alive for `state.full`)
            // to avoid `whisper-rs 0.16.0`'s unsound `set_abort_callback_safe` pointer cast/leak.
            unsafe extern "C" fn abort_trampoline(user_data: *mut std::ffi::c_void) -> bool {
                if user_data.is_null() {
                    return false;
                }
                let flag = unsafe { &*(user_data as *const AtomicBool) };
                flag.load(Ordering::Relaxed)
            }
            unsafe {
                params.set_abort_callback(Some(abort_trampoline));
                params.set_abort_callback_user_data(Arc::as_ptr(&cancel) as *mut std::ffi::c_void);
            }
            if let Some(prompt) = initial_prompt.as_deref() {
                // Strip interior NUL bytes so whisper-rs CString conversion cannot panic.
                let safe_prompt = prompt.replace('\0', "");
                if !safe_prompt.is_empty() {
                    params.set_initial_prompt(&safe_prompt);
                }
            }

            if cancel.load(Ordering::Acquire) {
                return Err(AgamError::Cancelled);
            }

            let res = state.full(params, &pcm);
            if cancel.load(Ordering::Acquire) {
                return Err(AgamError::Cancelled);
            }
            res.map_err(|e| AgamError::Asr(format!("whisper inference failed: {e}")))?;

            let num_segments = state.full_n_segments();
            let mut text = String::new();
            let mut segments = Vec::new();

            for i in 0..num_segments {
                let Some(seg) = state.get_segment(i) else {
                    continue;
                };
                let seg_text = seg
                    .to_str_lossy()
                    .map_err(|e| AgamError::Asr(format!("whisper segment text error: {e}")))?
                    .trim()
                    .to_string();
                if seg_text.is_empty() {
                    continue;
                }
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(&seg_text);
                if enable_timestamps {
                    // whisper timestamps are in centiseconds (10 ms units).
                    let start_ms = (seg.start_timestamp().max(0) as u64) * 10;
                    let end_ms = (seg.end_timestamp().max(0) as u64) * 10;
                    segments.push(TranscriptSegment {
                        start_ms,
                        end_ms,
                        text: seg_text,
                        confidence: None,
                    });
                }
            }

            let detected_lang = language.or_else(|| {
                let id = state.full_lang_id_from_state();
                whisper_rs::get_lang_str(id).map(str::to_string)
            });

            let duration_ms = orig_duration_ms;
            Ok(Transcript {
                text,
                language: detected_lang,
                duration_ms,
                latency_ms: started.elapsed().as_millis() as u64,
                engine: engine_id,
                segments,
            })
        })
        .await
        .map_err(|e| AgamError::Asr(format!("whisper worker panicked: {e}")))?
    }

    async fn start_stream(
        &self,
        _opts: &AsrOptions,
        _partial_tx: mpsc::Sender<String>,
    ) -> Result<Box<dyn StreamingSession>> {
        Err(AgamError::NotSupported(
            "whisper-rs backend is batch-oriented; use sherpa-onnx Zipformer or Deepgram for live streaming"
                .into(),
        ))
    }

    async fn unload(&self) -> Result<()> {
        let ctx_arc = Arc::clone(&self.ctx);
        tokio::task::spawn_blocking(move || -> Result<()> {
            let mut guard = ctx_arc
                .lock()
                .map_err(|_| AgamError::Asr("whisper context lock poisoned".into()))?;
            *guard = None;
            Ok(())
        })
        .await
        .map_err(|e| AgamError::Asr(format!("whisper unload panicked: {e}")))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech_like_burst(sample_rate: u32, duration_ms: usize) -> Vec<f32> {
        let count = (sample_rate as usize * duration_ms) / 1000;
        (0..count)
            .map(|i| {
                let t = i as f32 / sample_rate as f32;
                // Multi-harmonic 220/440/880 Hz signal inside speech ZCR/energy band.
                0.22 * (2.0 * std::f32::consts::PI * 220.0 * t).sin()
                    + 0.14 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
                    + 0.08 * (2.0 * std::f32::consts::PI * 880.0 * t).sin()
            })
            .collect()
    }

    #[test]
    fn default_params_keep_safe_audio_ctx_and_enable_proven_guards() {
        let cfg = WhisperParamsConfig::default();
        assert_eq!(cfg.audio_ctx, None);
        assert!(!cfg.single_segment);
        assert!(cfg.no_context);
        // Must stay false by default: `no_timestamps = true` breaks whisper.cpp >30s window seeking.
        assert!(!cfg.no_timestamps);
        assert!(cfg.suppress_nst);
    }

    #[test]
    fn trim_silence_preserves_150ms_head_and_200ms_tail_padding() {
        let sr = 16_000_u32;
        let lead_silence = vec![0.0_f32; sr as usize]; // 1000 ms
        let speech = speech_like_burst(sr, 400); // 400 ms
        let tail_silence = vec![0.0_f32; sr as usize]; // 1000 ms
        let mut full = Vec::new();
        full.extend_from_slice(&lead_silence);
        full.extend_from_slice(&speech);
        full.extend_from_slice(&tail_silence);

        let trimmed = trim_silence_with_padding(&full, sr).expect("speech must be retained");
        // 150 ms head + 400 ms speech + 6*20 ms hangover + 200 ms tail = ~870 ms (13,920 samples).
        let expected_head = (sr as usize * 150) / 1000;
        let expected_tail = (sr as usize * 200) / 1000;
        assert!(
            trimmed.len() >= speech.len() + expected_head + expected_tail,
            "trimmed length {} lost required padding",
            trimmed.len()
        );
        assert!(
            trimmed.len() < full.len(),
            "trimmed length {} did not trim excess silence from {}",
            trimmed.len(),
            full.len()
        );
        // Leading samples remain silence (head pad preserved), and speech peak survives intact.
        assert_eq!(trimmed[0], 0.0);
        assert!(trimmed.iter().any(|s| s.abs() > 0.25));
    }

    #[tokio::test]
    async fn silence_short_circuits_without_loading_model() {
        let engine = WhisperEngine::new(
            "whisper-test-missing",
            PathBuf::from("nonexistent/ggml-does-not-exist.bin"),
            false,
        );
        let silence = vec![0.0_f32; 16_000 * 2]; // 2 seconds pure digital silence
        let res = engine
            .transcribe(&silence, 16_000, &AsrOptions::default())
            .await
            .expect("silence must short-circuit without attempting to load missing model");
        assert!(res.text.is_empty());
        assert_eq!(res.duration_ms, 2_000);
        assert_eq!(res.latency_ms, 0);
        assert!(res.segments.is_empty());
    }
}
