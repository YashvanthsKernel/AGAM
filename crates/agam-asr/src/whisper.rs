use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use agam_core::{AgamError, Result};
use async_trait::async_trait;
use tokio::sync::mpsc;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::{
    AsrCaps, AsrOptions, BackendId, SpeechEngine, StreamingSession, Transcript, TranscriptSegment,
};

/// Choose a physical-core-friendly default thread count for CPU Whisper inference
/// so laptops are not oversubscribed by hyperthreaded logical core counts.
pub fn default_whisper_threads() -> i32 {
    let logical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    (logical / 2).clamp(2, 6) as i32
}

/// Local Whisper backend powered by `whisper-rs` (`whisper.cpp`).
///
/// Supports `initial_prompt` hotword biasing, automatic language detection,
/// timestamped segments, and lazy unload to release model weights when idle.
pub struct WhisperEngine {
    id: BackendId,
    model_path: PathBuf,
    use_gpu: bool,
    n_threads: i32,
    ctx: Arc<Mutex<Option<WhisperContext>>>,
}

impl WhisperEngine {
    pub fn new(id: impl Into<BackendId>, model_path: impl Into<PathBuf>, use_gpu: bool) -> Self {
        Self {
            id: id.into(),
            model_path: model_path.into(),
            use_gpu,
            n_threads: default_whisper_threads(),
            ctx: Arc::new(Mutex::new(None)),
        }
    }

    pub fn with_threads(mut self, n_threads: i32) -> Self {
        self.n_threads = n_threads.max(1);
        self
    }

    pub fn model_path(&self) -> &Path {
        &self.model_path
    }

    fn ensure_loaded(&self) -> Result<()> {
        let mut guard = self
            .ctx
            .lock()
            .map_err(|_| AgamError::Asr("whisper context lock poisoned".into()))?;
        if guard.is_some() {
            return Ok(());
        }
        if !self.model_path.exists() {
            return Err(AgamError::Asr(format!(
                "whisper model file not found: {}",
                self.model_path.display()
            )));
        }
        let mut params = WhisperContextParameters::default();
        params.use_gpu(self.use_gpu);
        let ctx = WhisperContext::new_with_params(&self.model_path, params)
            .map_err(|e| AgamError::Asr(format!("failed to load whisper model: {e}")))?;
        *guard = Some(ctx);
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
        self.ensure_loaded()?;

        let ctx_arc = Arc::clone(&self.ctx);
        let engine_id = self.id.clone();
        let pcm = samples.to_vec();
        let language = opts.language.clone();
        let initial_prompt = match (&opts.initial_prompt, opts.hotwords.is_empty()) {
            (Some(p), true) => Some(p.clone()),
            (None, false) => Some(opts.hotwords.join(", ")),
            (Some(p), false) => Some(format!("{p} {}", opts.hotwords.join(", "))),
            (None, true) => None,
        };
        let enable_timestamps = opts.enable_timestamps;
        let n_threads = self.n_threads;

        tokio::task::spawn_blocking(move || -> Result<Transcript> {
            let started = Instant::now();
            let guard = ctx_arc
                .lock()
                .map_err(|_| AgamError::Asr("whisper context lock poisoned".into()))?;
            let ctx = guard
                .as_ref()
                .ok_or_else(|| AgamError::Asr("whisper model not loaded".into()))?;
            let mut state = ctx
                .create_state()
                .map_err(|e| AgamError::Asr(format!("whisper create_state failed: {e}")))?;

            let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
            params.set_n_threads(n_threads);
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

            let duration_ms = (pcm.len() as u64 * 1000) / 16_000;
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
        let mut guard = self
            .ctx
            .lock()
            .map_err(|_| AgamError::Asr("whisper context lock poisoned".into()))?;
        *guard = None;
        Ok(())
    }
}
