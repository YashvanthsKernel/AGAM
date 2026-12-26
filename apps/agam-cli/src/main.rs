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
use clap::{Parser, Subcommand, ValueEnum};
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

    /// Benchmark ASR engines against a fixtures directory containing fixtures.toml.
    Bench {
        /// Directory containing fixtures.toml and audio files.
        #[arg(long, default_value = "tests/fixtures")]
        fixtures: PathBuf,
        /// Optional ASR backend ID override.
        #[arg(long)]
        engine: Option<String>,
    },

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
    List,
    /// Download a model by catalog ID with SHA-256 verification.
    Pull {
        /// Catalog model ID (e.g. silero-vad-v5, whisper-base).
        id: String,
    },
    /// Verify local SHA-256 integrity for one model or all installed models.
    Verify {
        /// Optional catalog model ID to verify.
        id: Option<String>,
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
    #[serde(default)]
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
        Commands::Bench { fixtures, engine } => {
            cmd_bench(&config, &fixtures, engine.as_deref()).await?;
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

async fn cmd_bench(
    config: &Config,
    fixtures_dir: &Path,
    engine_override: Option<&str>,
) -> anyhow::Result<()> {
    let manifest_path = fixtures_dir.join("fixtures.toml");
    let raw = std::fs::read_to_string(&manifest_path)
        .with_context(|| format!("failed to read {}", manifest_path.display()))?;
    let manifest: FixtureManifest = toml::from_str(&raw)
        .with_context(|| format!("failed to parse {}", manifest_path.display()))?;

    if manifest.fixtures.is_empty() {
        println!("No fixtures found in {}", manifest_path.display());
        return Ok(());
    }

    let registry: Arc<BackendRegistry> = default_asr_registry(config, None);
    let mut engine_ids: Vec<BackendId> = if let Some(eng) = engine_override {
        vec![BackendId::from(eng)]
    } else {
        registry.list_ids()
    };
    if engine_ids.is_empty() {
        engine_ids.push(BackendId::from(config.asr.default.as_str()));
    }

    println!(
        "{:<22} {:<20} {:>8} {:>9} {:>7} {:>7}  STATUS / VAD",
        "FIXTURE", "ENGINE", "DUR(ms)", "LAT(ms)", "RTF", "WER"
    );
    println!("{}", "-".repeat(98));

    for fx in &manifest.fixtures {
        let wav_path = fixtures_dir.join(&fx.file);
        let bytes = match std::fs::read(&wav_path) {
            Ok(b) => b,
            Err(e) => {
                println!(
                    "{:<22} {:<20} {:>8} {:>9} {:>7} {:>7}  missing file: {e}",
                    fx.id, "-", fx.duration_ms, "-", "-", "-"
                );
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

        // Run local Energy/ZCR VAD benchmark pass so fixtures always yield real signal metrics.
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
        let vad_match = (speech_frames > 0) == fx.contains_speech;
        println!(
            "{:<22} {:<20} {:>8} {:>9} {:>7.3} {:>7}  speech_frames={} ({})",
            fx.id,
            "vad-energy-zcr",
            duration_ms,
            vad_ms,
            compute_rtf(vad_ms, duration_ms),
            "-",
            speech_frames,
            if vad_match { "ok" } else { "mismatch" }
        );

        for eng_id in &engine_ids {
            let Some(engine) = registry.get(eng_id) else {
                println!(
                    "{:<22} {:<20} {:>8} {:>9} {:>7} {:>7}  not loaded",
                    fx.id, eng_id, duration_ms, "-", "-", "-"
                );
                continue;
            };
            if !engine.is_available().await {
                println!(
                    "{:<22} {:<20} {:>8} {:>9} {:>7} {:>7}  unavailable (download model or enable cloud)",
                    fx.id, eng_id, duration_ms, "-", "-", "-"
                );
                continue;
            }
            let started = Instant::now();
            match engine
                .transcribe(&samples, sr, &AsrOptions::default())
                .await
            {
                Ok(tx) => {
                    let lat_ms = started.elapsed().as_millis() as u64;
                    let rtf = compute_rtf(lat_ms, duration_ms);
                    let wer_str = fx
                        .reference
                        .as_deref()
                        .map(|r| format!("{:.2}", word_error_rate(r, &tx.text)))
                        .unwrap_or_else(|| "-".into());
                    let preview: String = tx.text.chars().take(36).collect();
                    println!(
                        "{:<22} {:<20} {:>8} {:>9} {:>7.3} {:>7}  \"{}\"",
                        fx.id, eng_id, duration_ms, lat_ms, rtf, wer_str, preview
                    );
                }
                Err(e) => {
                    let lat_ms = started.elapsed().as_millis() as u64;
                    println!(
                        "{:<22} {:<20} {:>8} {:>9} {:>7} {:>7}  error: {e}",
                        fx.id, eng_id, duration_ms, lat_ms, "-", "-"
                    );
                }
            }
        }
        let _ = fx.sample_rate;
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
    let manager = ModelManager::new(paths.models_dir.clone(), catalog)?;

    match action {
        ModelAction::List => {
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
        ModelAction::Pull { id } => {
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
        ModelAction::Verify { id } => {
            let targets = if let Some(target_id) = id {
                vec![(target_id.clone(), manager.status(&target_id).await?)]
            } else {
                manager
                    .list_statuses()
                    .await?
                    .into_iter()
                    .map(|(spec, st)| (spec.id, st))
                    .collect()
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

/// Simple word-level Levenshtein Word Error Rate (WER).
fn word_error_rate(reference: &str, hypothesis: &str) -> f64 {
    let ref_words: Vec<&str> = reference.split_whitespace().collect();
    let hyp_words: Vec<&str> = hypothesis.split_whitespace().collect();
    if ref_words.is_empty() {
        return if hyp_words.is_empty() { 0.0 } else { 1.0 };
    }
    let m = ref_words.len();
    let n = hyp_words.len();
    let mut dp = vec![vec![0usize; n + 1]; m + 1];
    for (i, row) in dp.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in dp[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=m {
        for j in 1..=n {
            let cost = usize::from(!ref_words[i - 1].eq_ignore_ascii_case(hyp_words[j - 1]));
            dp[i][j] = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
        }
    }
    dp[m][n] as f64 / m as f64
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
        assert!(matches!(bench.command, Some(Commands::Bench { .. })));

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
