use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use agam_asr::{AsrOptions, BackendId, BackendRegistry};
use agam_audio::{EnergyZcrVad, Vad, decode_wav};
use agam_core::{AppCategory, AppContext, AppPaths, Config};
use agam_engine::{available_asr_engines, default_asr_registry};
use agam_llm::{
    GeminiRefiner, OffRefiner, OllamaRefiner, OpenAiCompatRefiner, RefineRequest, Refiner,
    RulesRefiner, ToneProfile,
};
use agam_models::{ModelCatalog, ModelManager, ModelStatus};
use agam_store::{HistoryFilter, Store, day_string_from_ms, now_ms};
use agam_text::{DefaultTextProcessor, TextProcessor};
use anyhow::{Context, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::Deserialize;
use tokio::sync::mpsc;

#[derive(Debug, Parser)]
#[command(name = "agam-cli", version, about = "Agam headless CLI")]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Print discovered paths and effective configuration summary.
    Status,

    /// Transcribe a WAV audio file using the configured or selected ASR backend.
    Transcribe {
        /// Path to the input WAV file.
        file: PathBuf,
        /// Optional ASR backend ID override.
        #[arg(long)]
        engine: Option<String>,
        /// Optional ISO 639-1 language code (e.g. en, es, fr).
        #[arg(long)]
        language: Option<String>,
    },

    /// Benchmark ASR engines, VAD, 100-cycle engine lifecycle, and 10k-row SQLite history.
    Bench(Box<BenchArgs>),

    /// Clean up and refine text using rules or an LLM backend.
    Refine {
        /// Raw dictated text to refine.
        text: String,
        /// Refinement backend to invoke.
        #[arg(long, value_enum, default_value_t = LlmChoice::Rules)]
        llm: LlmChoice,
        /// Writing tone / context profile.
        #[arg(long, value_enum, default_value_t = ToneChoice::Neutral)]
        tone: ToneChoice,
        /// Optional model name override for LLM backends.
        #[arg(long)]
        model: Option<String>,
        /// Optional base URL override for ollama / openai-compatible backends.
        #[arg(long)]
        base_url: Option<String>,
    },

    /// Inspect, download, and verify local models.
    Models {
        #[command(subcommand)]
        action: ModelAction,
    },

    /// Search, list, and inspect dictation history in SQLite.
    History {
        #[command(subcommand)]
        action: HistoryAction,
    },

    /// Inspect configuration file contents and resolved paths.
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
}

#[derive(Debug, Args)]
struct BenchArgs {
    /// Directory containing fixtures.toml and audio files.
    #[arg(long, default_value = "tests/fixtures")]
    fixtures: PathBuf,
    /// Optional ASR backend ID override.
    #[arg(long)]
    engine: Option<String>,
    /// Emit structured JSON instead of a human-readable table.
    #[arg(long)]
    json: bool,
    /// Number of rapid start/stop/cancel engine lifecycle cycles to benchmark (0 disables).
    #[arg(long, default_value_t = 100)]
    cycles: usize,
    /// Number of synthetic history rows for the WAL/FTS5/stats benchmark (0 disables).
    #[arg(long, default_value_t = 10_000)]
    history_bench: usize,
    /// Optional path to a GGML Whisper model (requires `--features asr-whisper`).
    #[arg(long)]
    whisper_model: Option<PathBuf>,
    /// Optional path to an unpacked TinyASR `.tzf` model (requires `--features asr-tinyasr`).
    #[arg(long)]
    tinyasr_model: Option<PathBuf>,
    /// Optional path to an unpacked `silero_vad.onnx` model for TinyASR.
    #[arg(long)]
    vad_model: Option<PathBuf>,
    /// Optional path to an unpacked `tinypar.tpar` model for TinyASR.
    #[arg(long)]
    para_model: Option<PathBuf>,
    /// Optional path to an unpacked `tinylid.bin` model for TinyASR.
    #[arg(long)]
    lid_model: Option<PathBuf>,
    /// Optional language code passed to ASR (e.g. en, ta, hi).
    #[arg(long)]
    lang: Option<String>,
    /// Optional TinyASR beam width override (`1` = greedy, default `4`).
    #[arg(long)]
    beam: Option<usize>,
    /// Enable TinyASR low-CPU live streaming mode.
    #[arg(long)]
    low_cpu: bool,
    /// Also benchmark live `StreamingSession` (TTFT + release-to-final latency).
    #[arg(long)]
    stream: bool,
    /// Optional CPU thread count override (Whisper or TinyASR).
    #[arg(long)]
    threads: Option<i32>,
    /// Optional Whisper encoder `audio_ctx` override (e.g. 256, 384, 512, 768, 1500).
    #[arg(long)]
    audio_ctx: Option<i32>,
    /// Set Whisper `single_segment = true`.
    #[arg(long)]
    single_segment: bool,
    /// Set Whisper `no_context = true`.
    #[arg(long)]
    no_context: bool,
    /// Set Whisper `no_timestamps = true`.
    #[arg(long)]
    no_timestamps: bool,
    /// Set Whisper `suppress_nst = true`.
    #[arg(long)]
    suppress_nst: bool,
    /// Trim leading/trailing silence (150ms head / 200ms tail) and short-circuit pure silence via VAD.
    #[arg(long)]
    vad_trim: bool,
    /// Number of warm inference repetitions per fixture after cold model load.
    #[arg(long, default_value_t = 1)]
    reps: usize,
    /// Optional comma-separated subset of fixture IDs to run.
    #[arg(long)]
    only: Option<String>,
    /// Use GPU acceleration when Whisper backend is built with CUDA.
    #[arg(long)]
    use_gpu: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum LlmChoice {
    Rules,
    Off,
    Ollama,
    Openai,
    Gemini,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum ToneChoice {
    Neutral,
    Email,
    Chat,
    Code,
    Docs,
    Casual,
}

#[derive(Debug, Subcommand)]
enum ModelAction {
    /// List catalog models and local installation status.
    List {
        /// Optional override for the local models directory.
        #[arg(long)]
        models_dir: Option<PathBuf>,
    },
    /// Download a model by catalog ID with SHA-256 verification.
    Pull {
        /// Catalog model ID (e.g. silero-vad-v5, whisper-base).
        id: String,
        /// Optional override for the local models directory.
        #[arg(long)]
        models_dir: Option<PathBuf>,
    },
    /// Verify local SHA-256 integrity for one model or all installed models.
    Verify {
        /// Optional catalog model ID to verify.
        id: Option<String>,
        /// Optional override for the local models directory.
        #[arg(long)]
        models_dir: Option<PathBuf>,
    },
    /// Remove an installed or partial model by catalog ID.
    Rm {
        /// Catalog model ID to remove.
        id: String,
        /// Optional override for the local models directory.
        #[arg(long)]
        models_dir: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum HistoryAction {
    /// Full-text search dictation history.
    Search {
        /// FTS5 query string.
        query: String,
        /// Maximum number of results.
        #[arg(long, default_value_t = 20)]
        limit: u64,
        /// Optional SQLite database path override.
        #[arg(long)]
        db: Option<PathBuf>,
    },
    /// List recent dictation history entries.
    List {
        /// Maximum number of results.
        #[arg(long, default_value_t = 20)]
        limit: u64,
        /// Optional SQLite database path override.
        #[arg(long)]
        db: Option<PathBuf>,
    },
    /// Print aggregate usage statistics over the last N days.
    Stats {
        /// Lookback window in days.
        #[arg(long, default_value_t = 30)]
        days: i64,
        /// Optional SQLite database path override.
        #[arg(long)]
        db: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum ConfigAction {
    /// Print the effective configuration as TOML.
    Show,
    /// Print resolved config, data, and models paths.
    Path,
}

#[derive(Debug, Deserialize)]
struct FixtureManifest {
    fixtures: Vec<FixtureEntry>,
}

#[derive(Debug, Deserialize)]
struct FixtureEntry {
    id: String,
    file: String,
    #[serde(default)]
    sample_rate: u32,
    #[serde(default)]
    duration_ms: u64,
    #[serde(default)]
    contains_speech: bool,
    #[serde(default, alias = "reference_text")]
    reference: Option<String>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_target(false)
        .init();

    let cli = Cli::parse();
    let paths = AppPaths::discover()?;
    let config = Config::load(paths.config_path())?;

    match cli.command.unwrap_or(Commands::Status) {
        Commands::Status => {
            println!("config: {}", paths.config_file.display());
            println!("data:   {}", paths.data_dir.display());
            println!("models: {}", paths.models_dir.display());
            println!(
                "asr:    {} (fallback: {})",
                config.asr.default, config.asr.fallback
            );
            println!("llm:    {}", config.llm.default);
        }
        Commands::Transcribe {
            file,
            engine,
            language,
        } => {
            cmd_transcribe(&config, &file, engine.as_deref(), language).await?;
        }
        Commands::Bench(args) => {
            let BenchArgs {
                fixtures,
                engine,
                json,
                cycles,
                history_bench,
                whisper_model,
                tinyasr_model,
                vad_model,
                para_model,
                lid_model,
                lang,
                beam,
                low_cpu,
                stream,
                threads,
                audio_ctx,
                single_segment,
                no_context,
                no_timestamps,
                suppress_nst,
                vad_trim,
                reps,
                only,
                use_gpu,
            } = *args;
            cmd_bench(
                &config,
                &fixtures,
                engine.as_deref(),
                json,
                cycles,
                history_bench,
                whisper_model.as_deref(),
                BenchTinyAsrOpts {
                    model: tinyasr_model,
                    vad_model,
                    para_model,
                    lid_model,
                    lang,
                    beam,
                    low_cpu,
                    stream,
                },
                BenchWhisperOpts {
                    threads,
                    audio_ctx,
                    single_segment,
                    no_context,
                    no_timestamps,
                    suppress_nst,
                    vad_trim,
                    reps: reps.max(1),
                    only,
                    use_gpu,
                },
            )
            .await?;
        }
        Commands::Refine {
            text,
            llm,
            tone,
            model,
            base_url,
        } => {
            cmd_refine(&config, &text, llm, tone, model, base_url).await?;
        }
        Commands::Models { action } => {
            cmd_models(&paths, action).await?;
        }
        Commands::History { action } => {
            cmd_history(&paths, action).await?;
        }
        Commands::Config { action } => {
            cmd_config(&paths, &config, action)?;
        }
    }

    Ok(())
}

async fn cmd_transcribe(
    config: &Config,
    file: &Path,
    engine_override: Option<&str>,
    language: Option<String>,
) -> anyhow::Result<()> {
    let bytes = std::fs::read(file)
        .with_context(|| format!("failed to read WAV file {}", file.display()))?;
    let (samples, sample_rate) =
        decode_wav(&bytes).with_context(|| format!("failed to decode WAV {}", file.display()))?;
    let duration_ms = ((samples.len() as u64) * 1000) / u64::from(sample_rate.max(1));

    let registry = default_asr_registry(config, None);
    let mut asr_cfg = config.asr.clone();
    if let Some(eng) = engine_override {
        asr_cfg.default = eng.to_string();
        if registry.get(&BackendId::from(eng)).is_none() {
            eprintln!(
                "warning: ASR engine '{eng}' is not currently loaded/available; available catalog IDs: {}",
                available_asr_engines()
                    .iter()
                    .map(|e| e.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }

    let opts = AsrOptions {
        language,
        ..Default::default()
    };

    let started = Instant::now();
    let transcript = registry
        .transcribe_with_routing(&asr_cfg, None, &samples, sample_rate, &opts)
        .await
        .with_context(|| {
            format!(
                "transcription failed for {} (duration: {duration_ms} ms @ {sample_rate} Hz)",
                file.display()
            )
        })?;
    let wall_ms = started.elapsed().as_millis() as u64;

    println!("{}", transcript.text);
    eprintln!(
        "engine={} duration_ms={} latency_ms={} rtf={:.3}",
        transcript.engine,
        duration_ms,
        wall_ms,
        compute_rtf(wall_ms, duration_ms)
    );
    Ok(())
}

#[derive(Debug, Clone)]
struct BenchTinyAsrOpts {
    model: Option<PathBuf>,
    vad_model: Option<PathBuf>,
    para_model: Option<PathBuf>,
    lid_model: Option<PathBuf>,
    lang: Option<String>,
    beam: Option<usize>,
    low_cpu: bool,
    stream: bool,
}

#[derive(Debug, Clone)]
struct BenchWhisperOpts {
    threads: Option<i32>,
    audio_ctx: Option<i32>,
    single_segment: bool,
    no_context: bool,
    no_timestamps: bool,
    suppress_nst: bool,
    vad_trim: bool,
    reps: usize,
    only: Option<String>,
    use_gpu: bool,
}

#[derive(Debug, serde::Serialize)]
struct FixtureBenchRow {
    fixture: String,
    engine: String,
    duration_ms: u64,
    latency_ms: Option<u64>,
    rtf: Option<f64>,
    wer: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cer: Option<f64>,
    speech_frames: Option<usize>,
    vad_match: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    vad_short_circuited: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    warm_latencies_ms: Option<Vec<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    p50_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    p95_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_ttft_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_finish_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_partials: Option<usize>,
    status: String,
    preview: Option<String>,
}

#[derive(Debug, serde::Serialize)]
struct LatencySummary {
    samples: usize,
    median_ms: f64,
    p95_ms: f64,
    max_ms: f64,
    total_ms: f64,
}

#[derive(Debug, serde::Serialize)]
struct CycleBenchReport {
    cycles: usize,
    inserts: usize,
    cancels: usize,
    elapsed_ms: f64,
    cycle_latency: LatencySummary,
}

#[derive(Debug, serde::Serialize)]
struct HistoryBenchReport {
    rows: usize,
    db_bytes: u64,
    insert_batch_ms: f64,
    fts_search_20x: LatencySummary,
    fts_matches: u64,
    list_home_20x: LatencySummary,
    stats_totals_20x: LatencySummary,
    prune_audio_ms: f64,
    query_plans: Vec<(String, String)>,
}

#[derive(Debug, serde::Serialize)]
struct BenchJsonReport {
    fixtures_dir: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    cold_load_ms: Option<u64>,
    fixtures: Vec<FixtureBenchRow>,
    cycle_bench: Option<CycleBenchReport>,
    history_bench: Option<HistoryBenchReport>,
}

fn summarize_ms(samples: &mut [f64]) -> LatencySummary {
    if samples.is_empty() {
        return LatencySummary {
            samples: 0,
            median_ms: 0.0,
            p95_ms: 0.0,
            max_ms: 0.0,
            total_ms: 0.0,
        };
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = samples.len();
    let median = samples[n / 2];
    let p95_idx = ((n as f64 * 0.95).ceil() as usize)
        .saturating_sub(1)
        .min(n - 1);
    let total: f64 = samples.iter().sum();
    LatencySummary {
        samples: n,
        median_ms: (median * 1000.0).round() / 1000.0,
        p95_ms: (samples[p95_idx] * 1000.0).round() / 1000.0,
        max_ms: (samples[n - 1] * 1000.0).round() / 1000.0,
        total_ms: (total * 1000.0).round() / 1000.0,
    }
}

struct BenchHotkeys {
    _tx: mpsc::Sender<agam_platform::HotkeyEvent>,
    rx: std::sync::Mutex<Option<mpsc::Receiver<agam_platform::HotkeyEvent>>>,
}
impl BenchHotkeys {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel(8);
        Self {
            _tx: tx,
            rx: std::sync::Mutex::new(Some(rx)),
        }
    }
}
impl agam_platform::HotkeyService for BenchHotkeys {
    fn register(&self, _: &[agam_platform::HotkeyBinding]) -> agam_core::Result<()> {
        Ok(())
    }
    fn unregister_all(&self) -> agam_core::Result<()> {
        Ok(())
    }
    fn subscribe(&self) -> mpsc::Receiver<agam_platform::HotkeyEvent> {
        self.rx
            .lock()
            .unwrap()
            .take()
            .unwrap_or_else(|| mpsc::channel(1).1)
    }
}
struct BenchContext;
impl agam_platform::ContextService for BenchContext {
    fn active_context(&self) -> agam_core::Result<AppContext> {
        Ok(AppContext {
            app_name: "BenchApp".into(),
            ..Default::default()
        })
    }
    fn focused_textbox(&self) -> agam_core::Result<agam_core::TextBoxInfo> {
        Ok(agam_core::TextBoxInfo {
            is_editable: true,
            app_context: AppContext {
                app_name: "BenchApp".into(),
                ..Default::default()
            },
            ..Default::default()
        })
    }
    fn active_window_id(&self) -> Option<u64> {
        Some(1)
    }
}
struct BenchInserter(std::sync::atomic::AtomicUsize);
impl agam_platform::Inserter for BenchInserter {
    fn insert(
        &self,
        _text: &str,
        _strategy: agam_platform::InsertStrategy,
    ) -> agam_core::Result<agam_core::PasteOutcome> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(agam_core::PasteOutcome::Pasted)
    }
}
struct BenchMicMonitor;
impl agam_platform::MicActivityMonitor for BenchMicMonitor {
    fn active_mic_apps(&self) -> agam_core::Result<Vec<String>> {
        Ok(Vec::new())
    }
}
struct BenchKeychain;
impl agam_platform::KeychainStore for BenchKeychain {
    fn set_secret(&self, _: &str, _: &str) -> agam_core::Result<()> {
        Ok(())
    }
    fn get_secret(&self, _: &str) -> agam_core::Result<Option<String>> {
        Ok(None)
    }
    fn delete_secret(&self, _: &str) -> agam_core::Result<()> {
        Ok(())
    }
}
struct BenchAutostart;
impl agam_platform::AutostartService for BenchAutostart {
    fn is_enabled(&self) -> agam_core::Result<bool> {
        Ok(false)
    }
    fn set_enabled(&self, _: bool) -> agam_core::Result<()> {
        Ok(())
    }
}
struct BenchPlatform {
    hotkeys: BenchHotkeys,
    context: BenchContext,
    inserter: BenchInserter,
    mic: BenchMicMonitor,
    keychain: BenchKeychain,
    autostart: BenchAutostart,
}
impl agam_platform::Platform for BenchPlatform {
    fn permissions(&self) -> agam_core::Result<agam_platform::Permissions> {
        Ok(agam_platform::Permissions {
            microphone: agam_platform::PermissionStatus::Granted,
            accessibility: agam_platform::PermissionStatus::NotRequired,
            screen_audio_capture: agam_platform::PermissionStatus::NotRequired,
        })
    }
    fn hotkeys(&self) -> &dyn agam_platform::HotkeyService {
        &self.hotkeys
    }
    fn context(&self) -> &dyn agam_platform::ContextService {
        &self.context
    }
    fn inserter(&self) -> &dyn agam_platform::Inserter {
        &self.inserter
    }
    fn mic_monitor(&self) -> &dyn agam_platform::MicActivityMonitor {
        &self.mic
    }
    fn keychain(&self) -> &dyn agam_platform::KeychainStore {
        &self.keychain
    }
    fn autostart(&self) -> &dyn agam_platform::AutostartService {
        &self.autostart
    }
}
struct BenchCaptureStream {
    sr: u32,
    _frame_tx: mpsc::Sender<agam_audio::AudioFrame>,
}
impl agam_audio::AudioCaptureStream for BenchCaptureStream {
    fn stop(&mut self) -> agam_core::Result<Vec<f32>> {
        Ok(vec![0.05; 320])
    }
    fn sample_rate(&self) -> u32 {
        self.sr
    }
}
struct BenchCapture;
impl agam_audio::AudioCapture for BenchCapture {
    fn list_input_devices(&self) -> agam_core::Result<Vec<agam_audio::AudioDeviceInfo>> {
        Ok(Vec::new())
    }
    fn start(
        &self,
        _: Option<&str>,
        sr: u32,
        _: u32,
        frame_tx: mpsc::Sender<agam_audio::AudioFrame>,
    ) -> agam_core::Result<Box<dyn agam_audio::AudioCaptureStream>> {
        Ok(Box::new(BenchCaptureStream {
            sr,
            _frame_tx: frame_tx,
        }))
    }
}
struct BenchSpeechEngine(BackendId);
#[async_trait::async_trait]
impl agam_asr::SpeechEngine for BenchSpeechEngine {
    fn id(&self) -> BackendId {
        self.0.clone()
    }
    fn capabilities(&self) -> agam_asr::AsrCaps {
        agam_asr::AsrCaps {
            streaming: false,
            local: true,
            gpu_accelerated: false,
            timestamps: false,
            supported_languages: vec!["en".into()],
        }
    }
    async fn is_available(&self) -> bool {
        true
    }
    async fn transcribe(
        &self,
        _: &[f32],
        _: u32,
        _: &AsrOptions,
    ) -> agam_core::Result<agam_asr::Transcript> {
        Ok(agam_asr::Transcript {
            text: "bench cycle ok".into(),
            language: Some("en".into()),
            duration_ms: 20,
            latency_ms: 0,
            engine: self.0.clone(),
            segments: Vec::new(),
        })
    }
    async fn start_stream(
        &self,
        _: &AsrOptions,
        _: mpsc::Sender<String>,
    ) -> agam_core::Result<Box<dyn agam_asr::StreamingSession>> {
        Err(agam_core::AgamError::NotSupported("batch only".into()))
    }
}

async fn run_cycle_bench(cycles: usize) -> anyhow::Result<CycleBenchReport> {
    let plat = Arc::new(BenchPlatform {
        hotkeys: BenchHotkeys::new(),
        context: BenchContext,
        inserter: BenchInserter(std::sync::atomic::AtomicUsize::new(0)),
        mic: BenchMicMonitor,
        keychain: BenchKeychain,
        autostart: BenchAutostart,
    });
    let store = Store::open_in_memory().await?;
    let asr_reg = Arc::new(BackendRegistry::new(Arc::new(BenchSpeechEngine(
        BackendId::from("bench-asr"),
    ))));
    let mut cfg = Config::default();
    cfg.asr.default = "bench-asr".into();
    cfg.llm.default = "off".into();

    let (handle, task) = agam_engine::EngineBuilder::new(cfg, plat.clone(), store.clone())
        .asr_registry(asr_reg)
        .audio_capture(Arc::new(BenchCapture))
        .spawn();

    let mut rx = handle.subscribe();
    let mut cycle_ms = Vec::with_capacity(cycles);
    let mut expected_inserts = 0usize;
    let mut expected_cancels = 0usize;
    let total_start = Instant::now();

    for i in 0..cycles {
        let t0 = Instant::now();
        handle
            .send(agam_engine::EngineCommand::StartCapture {
                mode: agam_core::DictationMode::Dictation,
            })
            .await?;
        loop {
            if let Ok(agam_core::AgamEvent::StateChanged {
                state: agam_core::DictationState::Recording,
                ..
            }) = rx.recv().await
            {
                break;
            }
        }
        if i % 2 == 0 {
            expected_cancels += 1;
            handle.send(agam_engine::EngineCommand::Cancel).await?;
        } else {
            expected_inserts += 1;
            handle.send(agam_engine::EngineCommand::StopCapture).await?;
        }
        loop {
            if let Ok(agam_core::AgamEvent::StateChanged {
                state: agam_core::DictationState::Idle,
                ..
            }) = rx.recv().await
            {
                break;
            }
        }
        cycle_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
    }

    let elapsed_ms = total_start.elapsed().as_secs_f64() * 1000.0;
    let inserts = plat.inserter.0.load(std::sync::atomic::Ordering::Relaxed);
    let _ = handle.send(agam_engine::EngineCommand::Shutdown).await;
    let _ = task.await;
    anyhow::ensure!(
        inserts == expected_inserts,
        "cycle bench insert mismatch: got {inserts}, expected {expected_inserts}"
    );
    Ok(CycleBenchReport {
        cycles,
        inserts,
        cancels: expected_cancels,
        elapsed_ms: (elapsed_ms * 1000.0).round() / 1000.0,
        cycle_latency: summarize_ms(&mut cycle_ms),
    })
}

async fn run_history_bench(rows: usize) -> anyhow::Result<HistoryBenchReport> {
    let dir = tempfile::tempdir()?;
    let db_path = dir.path().join("bench_history.db");
    let store = Store::open(&db_path).await?;
    let apps = ["Code", "Slack", "Chrome", "Outlook", "Terminal"];
    let base_ts = 1_750_000_000_000i64;
    let mut batch = Vec::with_capacity(rows);
    for i in 0..rows {
        let text = if i % 250 == 0 {
            format!("Architecture note {i}: migrate telemetry to zephyrmesh quorum cluster")
        } else {
            format!("Routine dictation sample {i}: ship reliable local transcription updates")
        };
        let mut rec = agam_store::HistoryRecord::new(text.clone(), text);
        rec.created_at = base_ts + (i as i64) * 1_000;
        rec.app = apps[i % apps.len()].to_string();
        rec.duration_ms = 2_500;
        if i % 10 == 0 {
            rec.audio_opus = Some(vec![0u8; 512]);
        }
        batch.push(rec);
    }

    let t_ins = Instant::now();
    store.insert_history_batch(batch).await?;
    let insert_batch_ms = t_ins.elapsed().as_secs_f64() * 1000.0;

    let mut fts_ms = Vec::with_capacity(20);
    let mut fts_matches = 0u64;
    for _ in 0..20 {
        let t = Instant::now();
        let page = store
            .list_history(HistoryFilter {
                query: Some("zephyrmesh quorum".into()),
                limit: 25,
                ..Default::default()
            })
            .await?;
        fts_matches = page.total;
        fts_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }

    let mut home_ms = Vec::with_capacity(20);
    for _ in 0..20 {
        let t = Instant::now();
        let _ = store
            .list_history(HistoryFilter {
                archived: Some(false),
                limit: 200,
                ..Default::default()
            })
            .await?;
        home_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }

    let from_day = day_string_from_ms(base_ts);
    let to_day = day_string_from_ms(base_ts + (rows as i64) * 1_000);
    let mut stats_ms = Vec::with_capacity(20);
    for _ in 0..20 {
        let t = Instant::now();
        let _ = store.stats_totals(&from_day, &to_day).await?;
        stats_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }

    let t_prune = Instant::now();
    let _ = store
        .prune_audio_blobs_at(
            agam_core::RetentionPolicy::Days(1),
            base_ts + 40 * 86_400_000,
        )
        .await?;
    let prune_audio_ms = t_prune.elapsed().as_secs_f64() * 1000.0;

    let query_plans = store.explain_query_plans().await?;
    let db_bytes = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);

    Ok(HistoryBenchReport {
        rows,
        db_bytes,
        insert_batch_ms: (insert_batch_ms * 1000.0).round() / 1000.0,
        fts_search_20x: summarize_ms(&mut fts_ms),
        fts_matches,
        list_home_20x: summarize_ms(&mut home_ms),
        stats_totals_20x: summarize_ms(&mut stats_ms),
        prune_audio_ms: (prune_audio_ms * 1000.0).round() / 1000.0,
        query_plans,
    })
}

/// Delegate silence trimming to shared `agam_audio::trim_silence_with_padding` (150ms head / 200ms tail).
fn vad_trim_samples(samples: &[f32], sr: u32) -> Option<Vec<f32>> {
    agam_audio::trim_silence_with_padding(samples, sr, 150, 200)
}

#[allow(clippy::too_many_arguments)]
async fn cmd_bench(
    config: &Config,
    fixtures_dir: &Path,
    engine_override: Option<&str>,
    as_json: bool,
    cycles: usize,
    history_rows: usize,
    whisper_model: Option<&Path>,
    tinyasr_opts: BenchTinyAsrOpts,
    whisper_opts: BenchWhisperOpts,
) -> anyhow::Result<()> {
    let manifest_path = fixtures_dir.join("fixtures.toml");
    let raw = std::fs::read_to_string(&manifest_path)
        .with_context(|| format!("failed to read {}", manifest_path.display()))?;
    let manifest: FixtureManifest = toml::from_str(&raw)
        .with_context(|| format!("failed to parse {}", manifest_path.display()))?;

    let only_filter: Option<std::collections::HashSet<String>> =
        whisper_opts.only.as_ref().map(|s| {
            s.split(',')
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect()
        });

    let registry: Arc<BackendRegistry> = default_asr_registry(config, None);
    let mut cold_load_ms: Option<u64> = None;
    #[cfg(feature = "asr-tinyasr")]
    if let Some(ref model_path) = tinyasr_opts.model {
        let vad_path = tinyasr_opts.vad_model.clone().ok_or_else(|| {
            anyhow::anyhow!(
                "--vad-model <PATH_TO_SILERO_VAD_ONNX> is required with --tinyasr-model"
            )
        })?;
        let def_lang = tinyasr_opts.lang.clone().unwrap_or_else(|| "en".into());
        let mut cfg =
            agam_asr::TinyAsrConfig::new(model_path, vad_path, def_lang.clone(), vec![def_lang]);
        cfg.para_path = tinyasr_opts.para_model.clone();
        cfg.lid_path = tinyasr_opts.lid_model.clone();
        cfg.threads = whisper_opts.threads.map(|t| t.max(1) as usize);
        if let Some(b) = tinyasr_opts.beam {
            cfg.beam = b.max(1);
        }
        cfg.low_cpu = tinyasr_opts.low_cpu;
        let eng = agam_asr::TinyAsrEngine::new("tinyasr-local", cfg);
        cold_load_ms = Some(eng.preload().await?);
        registry.register(Arc::new(eng));
        let _ = registry.set_active(&BackendId::from("tinyasr-local"));
    }
    #[cfg(feature = "asr-whisper")]
    if let Some(model_path) = whisper_model {
        let mut eng =
            agam_asr::WhisperEngine::new("whisper-local", model_path, whisper_opts.use_gpu)
                .with_params_config(agam_asr::WhisperParamsConfig {
                    audio_ctx: whisper_opts.audio_ctx,
                    single_segment: whisper_opts.single_segment,
                    no_context: whisper_opts.no_context,
                    no_timestamps: whisper_opts.no_timestamps,
                    suppress_nst: whisper_opts.suppress_nst,
                });
        if let Some(t) = whisper_opts.threads {
            eng = eng.with_threads(t);
        }
        cold_load_ms = Some(eng.preload()?);
        registry.register(Arc::new(eng));
        let _ = registry.set_active(&BackendId::from("whisper-local"));
    }
    #[cfg(not(feature = "asr-whisper"))]
    let _ = (whisper_model, &whisper_opts);

    let mut engine_ids: Vec<BackendId> = if let Some(eng) = engine_override {
        vec![BackendId::from(eng)]
    } else if cfg!(feature = "asr-tinyasr") && tinyasr_opts.model.is_some() {
        vec![BackendId::from("tinyasr-local")]
    } else if cfg!(feature = "asr-whisper") && whisper_model.is_some() {
        vec![BackendId::from("whisper-local")]
    } else {
        registry.list_ids()
    };
    if engine_ids.is_empty() {
        engine_ids.push(BackendId::from(config.asr.default.as_str()));
    }

    let mut rows = Vec::new();
    if !as_json {
        println!(
            "{:<22} {:<20} {:>8} {:>9} {:>7} {:>7}  STATUS / VAD",
            "FIXTURE", "ENGINE", "DUR(ms)", "LAT(ms)", "RTF", "WER"
        );
        println!("{}", "-".repeat(98));
    }

    for fx in &manifest.fixtures {
        if let Some(ref allow) = only_filter
            && !allow.contains(&fx.id)
        {
            continue;
        }
        let wav_path = fixtures_dir.join(&fx.file);
        let bytes = match std::fs::read(&wav_path) {
            Ok(b) => b,
            Err(e) => {
                if !as_json {
                    println!(
                        "{:<22} {:<20} {:>8} {:>9} {:>7} {:>7}  missing file: {e}",
                        fx.id, "-", fx.duration_ms, "-", "-", "-"
                    );
                }
                rows.push(FixtureBenchRow {
                    fixture: fx.id.clone(),
                    engine: "-".into(),
                    duration_ms: fx.duration_ms,
                    latency_ms: None,
                    rtf: None,
                    wer: None,
                    cer: None,
                    speech_frames: None,
                    vad_match: None,
                    vad_short_circuited: None,
                    warm_latencies_ms: None,
                    p50_ms: None,
                    p95_ms: None,
                    min_ms: None,
                    max_ms: None,
                    stream_ttft_ms: None,
                    stream_finish_ms: None,
                    stream_partials: None,
                    status: format!("missing file: {e}"),
                    preview: None,
                });
                continue;
            }
        };
        let (samples, sr) = decode_wav(&bytes)
            .with_context(|| format!("failed to decode fixture {}", wav_path.display()))?;
        let duration_ms = if fx.duration_ms > 0 {
            fx.duration_ms
        } else {
            ((samples.len() as u64) * 1000) / u64::from(sr.max(1))
        };

        let vad_start = Instant::now();
        let mut vad = EnergyZcrVad::default();
        let frame_len = (sr as usize * 20) / 1000;
        let speech_frames = if frame_len > 0 {
            samples
                .chunks(frame_len)
                .filter(|c| vad.process(c, sr).map(|d| d.is_speech).unwrap_or(false))
                .count()
        } else {
            0
        };
        let vad_ms = vad_start.elapsed().as_millis() as u64;
        let vad_rtf = compute_rtf(vad_ms, duration_ms);
        let vad_match = (speech_frames > 0) == fx.contains_speech;
        if !as_json {
            println!(
                "{:<22} {:<20} {:>8} {:>9} {:>7.3} {:>7}  speech_frames={} ({})",
                fx.id,
                "vad-energy-zcr",
                duration_ms,
                vad_ms,
                vad_rtf,
                "-",
                speech_frames,
                if vad_match { "ok" } else { "mismatch" }
            );
        }
        rows.push(FixtureBenchRow {
            fixture: fx.id.clone(),
            engine: "vad-energy-zcr".into(),
            duration_ms,
            latency_ms: Some(vad_ms),
            rtf: Some(vad_rtf),
            wer: None,
            cer: None,
            speech_frames: Some(speech_frames),
            vad_match: Some(vad_match),
            vad_short_circuited: None,
            warm_latencies_ms: None,
            p50_ms: None,
            p95_ms: None,
            min_ms: None,
            max_ms: None,
            stream_ttft_ms: None,
            stream_finish_ms: None,
            stream_partials: None,
            status: if vad_match {
                "ok".into()
            } else {
                "mismatch".into()
            },
            preview: None,
        });

        for eng_id in &engine_ids {
            let Some(engine) = registry.get(eng_id) else {
                if !as_json {
                    println!(
                        "{:<22} {:<20} {:>8} {:>9} {:>7} {:>7}  not loaded",
                        fx.id, eng_id, duration_ms, "-", "-", "-"
                    );
                }
                rows.push(FixtureBenchRow {
                    fixture: fx.id.clone(),
                    engine: eng_id.to_string(),
                    duration_ms,
                    latency_ms: None,
                    rtf: None,
                    wer: None,
                    cer: None,
                    speech_frames: None,
                    vad_match: None,
                    vad_short_circuited: None,
                    warm_latencies_ms: None,
                    p50_ms: None,
                    p95_ms: None,
                    min_ms: None,
                    max_ms: None,
                    stream_ttft_ms: None,
                    stream_finish_ms: None,
                    stream_partials: None,
                    status: "not loaded".into(),
                    preview: None,
                });
                continue;
            };
            if !engine.is_available().await {
                if !as_json {
                    println!(
                        "{:<22} {:<20} {:>8} {:>9} {:>7} {:>7}  unavailable (download model or enable cloud)",
                        fx.id, eng_id, duration_ms, "-", "-", "-"
                    );
                }
                rows.push(FixtureBenchRow {
                    fixture: fx.id.clone(),
                    engine: eng_id.to_string(),
                    duration_ms,
                    latency_ms: None,
                    rtf: None,
                    wer: None,
                    cer: None,
                    speech_frames: None,
                    vad_match: None,
                    vad_short_circuited: None,
                    warm_latencies_ms: None,
                    p50_ms: None,
                    p95_ms: None,
                    min_ms: None,
                    max_ms: None,
                    stream_ttft_ms: None,
                    stream_finish_ms: None,
                    stream_partials: None,
                    status: "unavailable".into(),
                    preview: None,
                });
                continue;
            }
            let (input_samples, short_circuited) = if whisper_opts.vad_trim {
                match vad_trim_samples(&samples, sr) {
                    Some(trimmed) => (trimmed, false),
                    None => (Vec::new(), true),
                }
            } else {
                (samples.clone(), false)
            };

            if short_circuited {
                rows.push(FixtureBenchRow {
                    fixture: fx.id.clone(),
                    engine: eng_id.to_string(),
                    duration_ms,
                    latency_ms: Some(0),
                    rtf: Some(0.0),
                    wer: fx.reference.as_deref().map(|r| eval_wer(r, "")),
                    cer: fx
                        .reference
                        .as_deref()
                        .map(|r| agam_text::eval::character_error_rate(r, "")),
                    speech_frames: Some(0),
                    vad_match: Some(true),
                    vad_short_circuited: Some(true),
                    warm_latencies_ms: Some(vec![0.0; whisper_opts.reps]),
                    p50_ms: Some(0.0),
                    p95_ms: Some(0.0),
                    min_ms: Some(0.0),
                    max_ms: Some(0.0),
                    stream_ttft_ms: None,
                    stream_finish_ms: None,
                    stream_partials: None,
                    status: "ok".into(),
                    preview: Some(String::new()),
                });
                continue;
            }

            let asr_opts = AsrOptions {
                language: tinyasr_opts.lang.clone(),
                ..Default::default()
            };
            let mut lats = Vec::with_capacity(whisper_opts.reps);
            let mut last_text = String::new();
            let mut err_msg: Option<String> = None;
            let mut stream_ttft_ms: Option<f64> = None;
            let mut stream_finish_ms: Option<f64> = None;
            let mut stream_partials: Option<usize> = None;

            if tinyasr_opts.stream && engine.capabilities().streaming {
                let (ptx, mut prx) = mpsc::channel::<String>(64);
                let started = Instant::now();
                match engine.start_stream(&asr_opts, ptx).await {
                    Ok(mut sess) => {
                        let chunk_len = (sr as usize * 160) / 1000; // 160 ms chunks
                        let mut first_partial_ms: Option<f64> = None;
                        let mut pcount = 0usize;
                        for chunk in input_samples.chunks(chunk_len.max(1)) {
                            let _ = sess.push_audio(chunk, sr).await;
                            while prx.try_recv().is_ok() {
                                if first_partial_ms.is_none() {
                                    first_partial_ms =
                                        Some(started.elapsed().as_secs_f64() * 1000.0);
                                }
                                pcount += 1;
                            }
                        }
                        let fin_started = Instant::now();
                        match sess.finish().await {
                            Ok(tx) => {
                                let fin_ms = fin_started.elapsed().as_secs_f64() * 1000.0;
                                while prx.try_recv().is_ok() {
                                    if first_partial_ms.is_none() {
                                        first_partial_ms =
                                            Some(started.elapsed().as_secs_f64() * 1000.0);
                                    }
                                    pcount += 1;
                                }
                                lats.push(fin_ms);
                                stream_ttft_ms = first_partial_ms;
                                stream_finish_ms = Some((fin_ms * 1000.0).round() / 1000.0);
                                stream_partials = Some(pcount);
                                last_text = tx.text;
                            }
                            Err(e) => err_msg = Some(e.to_string()),
                        }
                    }
                    Err(e) => err_msg = Some(e.to_string()),
                }
            } else {
                for _ in 0..whisper_opts.reps {
                    let started = Instant::now();
                    match engine.transcribe(&input_samples, sr, &asr_opts).await {
                        Ok(tx) => {
                            lats.push(started.elapsed().as_secs_f64() * 1000.0);
                            last_text = tx.text;
                        }
                        Err(e) => {
                            lats.push(started.elapsed().as_secs_f64() * 1000.0);
                            err_msg = Some(e.to_string());
                            break;
                        }
                    }
                }
            }
            if let Some(e) = err_msg {
                let lat_ms = lats.last().copied().unwrap_or(0.0).round() as u64;
                if !as_json {
                    println!(
                        "{:<22} {:<20} {:>8} {:>9} {:>7} {:>7}  error: {e}",
                        fx.id, eng_id, duration_ms, lat_ms, "-", "-"
                    );
                }
                rows.push(FixtureBenchRow {
                    fixture: fx.id.clone(),
                    engine: eng_id.to_string(),
                    duration_ms,
                    latency_ms: Some(lat_ms),
                    rtf: None,
                    wer: None,
                    cer: None,
                    speech_frames: None,
                    vad_match: None,
                    vad_short_circuited: Some(false),
                    warm_latencies_ms: Some(lats),
                    p50_ms: None,
                    p95_ms: None,
                    min_ms: None,
                    max_ms: None,
                    stream_ttft_ms,
                    stream_finish_ms,
                    stream_partials,
                    status: format!("error: {e}"),
                    preview: None,
                });
            } else {
                let mut sorted = lats.clone();
                sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let summary = summarize_ms(&mut sorted.clone());
                let min_v = sorted.first().copied().unwrap_or(0.0);
                let lat_ms = summary.median_ms.round() as u64;
                let rtf = compute_rtf(lat_ms, duration_ms);
                let wer_opt = fx.reference.as_deref().map(|r| eval_wer(r, &last_text));
                let cer_opt = fx
                    .reference
                    .as_deref()
                    .map(|r| agam_text::eval::character_error_rate(r, &last_text));
                let wer_str = wer_opt
                    .map(|w| format!("{w:.2}"))
                    .unwrap_or_else(|| "-".into());
                let preview: String = last_text.chars().take(60).collect();
                if !as_json {
                    println!(
                        "{:<22} {:<20} {:>8} {:>9} {:>7.3} {:>7}  \"{}\"",
                        fx.id, eng_id, duration_ms, lat_ms, rtf, wer_str, preview
                    );
                }
                rows.push(FixtureBenchRow {
                    fixture: fx.id.clone(),
                    engine: eng_id.to_string(),
                    duration_ms,
                    latency_ms: Some(lat_ms),
                    rtf: Some((rtf * 1000.0).round() / 1000.0),
                    wer: wer_opt.map(|w| (w * 1000.0).round() / 1000.0),
                    cer: cer_opt.map(|c| (c * 1000.0).round() / 1000.0),
                    speech_frames: None,
                    vad_match: None,
                    vad_short_circuited: Some(false),
                    warm_latencies_ms: Some(lats),
                    p50_ms: Some(summary.median_ms),
                    p95_ms: Some(summary.p95_ms),
                    min_ms: Some((min_v * 1000.0).round() / 1000.0),
                    max_ms: Some(summary.max_ms),
                    stream_ttft_ms: stream_ttft_ms.map(|v| (v * 1000.0).round() / 1000.0),
                    stream_finish_ms,
                    stream_partials,
                    status: "ok".into(),
                    preview: Some(preview),
                });
            }
        }
        let _ = fx.sample_rate;
    }

    let cycle_bench = if cycles > 0 {
        Some(run_cycle_bench(cycles).await?)
    } else {
        None
    };

    let history_bench = if history_rows > 0 {
        Some(run_history_bench(history_rows).await?)
    } else {
        None
    };

    if as_json {
        let report = BenchJsonReport {
            fixtures_dir: fixtures_dir.display().to_string(),
            cold_load_ms,
            fixtures: rows,
            cycle_bench,
            history_bench,
        };
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        if let Some(cb) = cycle_bench {
            println!(
                "\nCycle bench: {} cycles (inserts={}, cancels={}) total={:.1} ms median={:.2} ms p95={:.2} ms",
                cb.cycles,
                cb.inserts,
                cb.cancels,
                cb.elapsed_ms,
                cb.cycle_latency.median_ms,
                cb.cycle_latency.p95_ms
            );
        }
        if let Some(hb) = history_bench {
            println!(
                "\nHistory bench: {} rows ({}) insert={:.1} ms fts_med={:.2} ms fts_p95={:.2} ms home_med={:.2} ms stats_med={:.2} ms prune={:.1} ms",
                hb.rows,
                format_bytes(hb.db_bytes),
                hb.insert_batch_ms,
                hb.fts_search_20x.median_ms,
                hb.fts_search_20x.p95_ms,
                hb.list_home_20x.median_ms,
                hb.stats_totals_20x.median_ms,
                hb.prune_audio_ms
            );
            for (q, p) in hb.query_plans {
                println!("  plan[{q}]: {p}");
            }
        }
    }

    Ok(())
}

async fn cmd_refine(
    config: &Config,
    raw_text: &str,
    llm: LlmChoice,
    tone: ToneChoice,
    model_override: Option<String>,
    base_url_override: Option<String>,
) -> anyhow::Result<()> {
    let (tone_profile, category) = map_tone(tone);
    let ctx = AppContext {
        app_name: "agam-cli".to_string(),
        category,
        ..Default::default()
    };

    // Always run deterministic text processor first unless LLM is explicitly disabled (`off`).
    let cleaned = if llm == LlmChoice::Off {
        raw_text.to_string()
    } else {
        let proc = DefaultTextProcessor::default();
        proc.process(raw_text, &ctx, &[], &[], &[])?.cleaned_text
    };

    let refiner: Arc<dyn Refiner> = match llm {
        LlmChoice::Rules => Arc::new(RulesRefiner::new()),
        LlmChoice::Off => Arc::new(OffRefiner::new()),
        LlmChoice::Ollama => {
            let mut cfg = config.llm.ollama.clone();
            if let Some(m) = model_override {
                cfg.model = m;
            }
            if let Some(u) = base_url_override {
                cfg.base_url = u;
            }
            Arc::new(OllamaRefiner::new(&cfg))
        }
        LlmChoice::Openai => {
            let mut cfg = config.llm.openai_compat.clone();
            if let Some(m) = model_override {
                cfg.model = m;
            }
            if let Some(u) = base_url_override {
                cfg.base_url = u;
            }
            Arc::new(OpenAiCompatRefiner::new(&cfg, None))
        }
        LlmChoice::Gemini => {
            let mut cfg = config.llm.gemini.clone();
            if let Some(m) = model_override {
                cfg.model = m;
            }
            Arc::new(GeminiRefiner::new(&cfg, None))
        }
    };

    let req = RefineRequest {
        raw_text: cleaned,
        language: config.asr.language.clone(),
        tone: tone_profile,
        app_context: ctx,
        category,
        dictionary_hints: Vec::new(),
        text_before_caret: None,
        timeout_ms: config.llm.timeout_ms,
    };

    let resp = refiner.refine(&req).await?;
    println!("{}", resp.text);
    eprintln!(
        "engine={} latency_ms={} fallback={}",
        resp.engine, resp.latency_ms, resp.used_fallback
    );
    Ok(())
}

async fn cmd_models(paths: &AppPaths, action: ModelAction) -> anyhow::Result<()> {
    let catalog = ModelCatalog::embedded()?;
    let override_dir = match &action {
        ModelAction::List { models_dir }
        | ModelAction::Pull { models_dir, .. }
        | ModelAction::Verify { models_dir, .. }
        | ModelAction::Rm { models_dir, .. } => models_dir.clone(),
    };
    let models_dir = override_dir.unwrap_or_else(|| paths.models_dir.clone());
    let manager = ModelManager::new(models_dir, catalog)?;

    match action {
        ModelAction::List { .. } => {
            let statuses = manager.list_statuses().await?;
            println!(
                "{:<28} {:<12} {:>10} {:<14} DISPLAY NAME",
                "ID", "KIND", "SIZE", "STATUS"
            );
            println!("{}", "-".repeat(98));
            for (spec, status) in statuses {
                let st_label = match status {
                    ModelStatus::NotInstalled => "not installed".to_string(),
                    ModelStatus::Downloading { downloaded, .. } => {
                        format!("partial ({})", format_bytes(downloaded))
                    }
                    ModelStatus::Installed { .. } => "installed".to_string(),
                    ModelStatus::Corrupt { .. } => "corrupt".to_string(),
                };
                println!(
                    "{:<28} {:<12} {:>10} {:<14} {}",
                    spec.id,
                    format!("{:?}", spec.kind).to_ascii_lowercase(),
                    format_bytes(spec.size_bytes),
                    st_label,
                    spec.display_name
                );
            }
        }
        ModelAction::Pull { id, .. } => {
            let (tx, mut rx) = mpsc::channel::<agam_models::DownloadProgress>(64);
            let progress_task = tokio::spawn(async move {
                while let Some(p) = rx.recv().await {
                    let pct = p
                        .total
                        .filter(|&t| t > 0)
                        .map(|t| format!("{:.1}%", (p.downloaded as f64 * 100.0) / t as f64))
                        .unwrap_or_else(|| "?".into());
                    let total_str = p.total.map(format_bytes).unwrap_or_else(|| "?".into());
                    eprint!(
                        "\rDownloading {}: {} / {} ({}) @ {}/s   ",
                        p.model_id,
                        format_bytes(p.downloaded),
                        total_str,
                        pct,
                        format_bytes(p.bytes_per_sec)
                    );
                    let _ = std::io::stderr().flush();
                }
                eprintln!();
            });
            let path = manager.download(&id, Some(tx), None).await?;
            let _ = progress_task.await;
            println!("Installed '{id}' at {}", path.display());
        }
        ModelAction::Verify { id, .. } => {
            let targets = if let Some(target_id) = id {
                vec![(target_id.clone(), manager.verify(&target_id).await?)]
            } else {
                let mut out = Vec::new();
                for spec in manager.catalog().all() {
                    if matches!(manager.status(&spec.id).await?, ModelStatus::NotInstalled) {
                        continue;
                    }
                    out.push((spec.id.clone(), manager.verify(&spec.id).await?));
                }
                out
            };

            let mut corrupt = 0usize;
            for (model_id, status) in targets {
                match status {
                    ModelStatus::Installed { path, size_bytes } => {
                        println!("OK      {model_id} ({}, {path})", format_bytes(size_bytes));
                    }
                    ModelStatus::Corrupt { reason } => {
                        println!("CORRUPT {model_id}: {reason}");
                        corrupt += 1;
                    }
                    ModelStatus::Downloading { downloaded, .. } => {
                        println!(
                            "PARTIAL {model_id} ({} downloaded)",
                            format_bytes(downloaded)
                        );
                    }
                    ModelStatus::NotInstalled => {
                        println!("ABSENT  {model_id}");
                    }
                }
            }
            if corrupt > 0 {
                bail!("{corrupt} model(s) failed integrity verification");
            }
        }
        ModelAction::Rm { id, .. } => {
            manager.remove(&id).await?;
            println!("Removed '{id}'");
        }
    }

    Ok(())
}

async fn cmd_history(paths: &AppPaths, action: HistoryAction) -> anyhow::Result<()> {
    match action {
        HistoryAction::Search { query, limit, db } => {
            let store = open_store(paths, db).await?;
            let page = store
                .list_history(HistoryFilter {
                    query: Some(query),
                    limit,
                    ..Default::default()
                })
                .await?;
            print_history_page(&page.items, page.total);
        }
        HistoryAction::List { limit, db } => {
            let store = open_store(paths, db).await?;
            let page = store
                .list_history(HistoryFilter {
                    limit,
                    ..Default::default()
                })
                .await?;
            print_history_page(&page.items, page.total);
        }
        HistoryAction::Stats { days, db } => {
            let store = open_store(paths, db).await?;
            let now = now_ms();
            let from_ms = now - (days.max(1) - 1) * 86_400_000;
            let from_day = day_string_from_ms(from_ms);
            let to_day = day_string_from_ms(now);
            let summary = store.stats_totals(&from_day, &to_day).await?;
            println!("Range:         {} .. {}", summary.from_day, summary.to_day);
            println!("Dictations:    {}", summary.total_dictations);
            println!("Words:         {}", summary.total_words);
            println!("Avg WPM:       {:.1}", summary.avg_wpm);
            println!("Time saved:    {}s", summary.total_time_saved_s);
        }
    }
    Ok(())
}

async fn open_store(paths: &AppPaths, db_override: Option<PathBuf>) -> anyhow::Result<Store> {
    let db_path = db_override.unwrap_or_else(|| paths.data_dir.join("agam.db"));
    Ok(Store::open(&db_path).await?)
}

fn print_history_page(items: &[agam_store::HistoryRecord], total: u64) {
    if items.is_empty() {
        println!("No matching history records (total: {total}).");
        return;
    }
    for rec in items {
        let ts = chrono::DateTime::from_timestamp_millis(rec.created_at)
            .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
            .unwrap_or_else(|| rec.created_at.to_string());
        println!(
            "[{}] {} ({}/{}) [{}]: {}",
            ts, rec.app, rec.asr_engine, rec.llm_engine, rec.status, rec.final_text
        );
    }
    println!("({} of {} shown)", items.len(), total);
}

fn cmd_config(paths: &AppPaths, config: &Config, action: ConfigAction) -> anyhow::Result<()> {
    match action {
        ConfigAction::Show => {
            println!("{}", toml::to_string_pretty(config)?);
        }
        ConfigAction::Path => {
            println!("config: {}", paths.config_file.display());
            println!("data:   {}", paths.data_dir.display());
            println!("models: {}", paths.models_dir.display());
        }
    }
    Ok(())
}

fn map_tone(choice: ToneChoice) -> (ToneProfile, AppCategory) {
    match choice {
        ToneChoice::Neutral => (ToneProfile::Neutral, AppCategory::Other),
        ToneChoice::Email => (ToneProfile::Professional, AppCategory::Email),
        ToneChoice::Chat => (ToneProfile::Casual, AppCategory::Chat),
        ToneChoice::Code => (ToneProfile::Technical, AppCategory::Ide),
        ToneChoice::Docs => (ToneProfile::Neutral, AppCategory::Docs),
        ToneChoice::Casual => (ToneProfile::Casual, AppCategory::Other),
    }
}

fn compute_rtf(latency_ms: u64, duration_ms: u64) -> f64 {
    if duration_ms == 0 {
        0.0
    } else {
        latency_ms as f64 / duration_ms as f64
    }
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.1} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// Normalized WER via shared `agam_text::eval::word_error_rate` (strips punctuation & normalizes casing).
fn eval_wer(reference: &str, hypothesis: &str) -> f64 {
    agam_text::eval::word_error_rate(reference, hypothesis)
}

/// Word Error Rate wrapper kept for local tests.
#[cfg(test)]
fn word_error_rate(reference: &str, hypothesis: &str) -> f64 {
    eval_wer(reference, hypothesis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_transcribe_subcommand() {
        let cli = Cli::try_parse_from([
            "agam-cli",
            "transcribe",
            "sample.wav",
            "--engine",
            "whisper-base",
            "--language",
            "en",
        ])
        .unwrap();
        match cli.command {
            Some(Commands::Transcribe {
                file,
                engine,
                language,
            }) => {
                assert_eq!(file, PathBuf::from("sample.wav"));
                assert_eq!(engine.as_deref(), Some("whisper-base"));
                assert_eq!(language.as_deref(), Some("en"));
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn parse_bench_refine_models_history_config() {
        let bench =
            Cli::try_parse_from(["agam-cli", "bench", "--fixtures", "tests/fixtures"]).unwrap();
        assert!(matches!(bench.command, Some(Commands::Bench(_))));

        let refine = Cli::try_parse_from([
            "agam-cli", "refine", "um hello", "--llm", "ollama", "--tone", "email", "--model",
            "qwen3:4b",
        ])
        .unwrap();
        match refine.command {
            Some(Commands::Refine {
                llm, tone, model, ..
            }) => {
                assert_eq!(llm, LlmChoice::Ollama);
                assert_eq!(tone, ToneChoice::Email);
                assert_eq!(model.as_deref(), Some("qwen3:4b"));
            }
            other => panic!("unexpected: {other:?}"),
        }

        let models = Cli::try_parse_from(["agam-cli", "models", "pull", "whisper-base"]).unwrap();
        assert!(matches!(
            models.command,
            Some(Commands::Models {
                action: ModelAction::Pull { .. }
            })
        ));

        let hist = Cli::try_parse_from([
            "agam-cli",
            "history",
            "search",
            "quarterly report",
            "--limit",
            "5",
        ])
        .unwrap();
        assert!(matches!(
            hist.command,
            Some(Commands::History {
                action: HistoryAction::Search { limit: 5, .. }
            })
        ));

        let cfg = Cli::try_parse_from(["agam-cli", "config", "show"]).unwrap();
        assert!(matches!(
            cfg.command,
            Some(Commands::Config {
                action: ConfigAction::Show
            })
        ));
    }

    #[test]
    fn wer_computation_handles_exact_substitution_and_empty() {
        assert_eq!(word_error_rate("hello world", "Hello world"), 0.0);
        assert!((word_error_rate("the quick brown fox", "the fast brown fox") - 0.25).abs() < 1e-6);
        assert_eq!(word_error_rate("", ""), 0.0);
        assert_eq!(word_error_rate("", "extra"), 1.0);
    }

    #[test]
    fn format_bytes_and_rtf() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KiB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MiB");
        assert!((compute_rtf(250, 1000) - 0.25).abs() < 1e-6);
        assert_eq!(compute_rtf(100, 0), 0.0);
    }
}
