use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agam_core::{AppPaths, Config};
use agam_engine::{
    EngineBuilder, EngineOptions, available_asr_engines, available_llm_engines,
    default_asr_registry, default_llm_registry,
};
use agam_models::{ModelCatalog, ModelManager};
use agam_platform::SingleInstanceGuard;
use agam_platform::os::shared::SharedSingleInstanceGuard;
use agam_store::Store;
use agam_ui::{UiApp, UiConfig, UiContext, icons, sounds};
use clap::Parser;
use tracing::{info, warn};

/// Agam — Local-first, open-source voice dictation and meeting assistant.
#[derive(Debug, Parser)]
#[command(name = "agam", version)]
struct Cli {
    /// Run non-interactive initialization checks, print JSON summary, and exit 0.
    #[arg(long)]
    headless_smoke: bool,

    /// Open the Hub window immediately on startup.
    #[arg(long)]
    open_hub: bool,

    /// Start minimized to the system tray without opening the Hub window.
    #[arg(long)]
    tray_only: bool,

    /// Override path to config.toml.
    #[arg(long)]
    config: Option<PathBuf>,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let paths = AppPaths::discover()?;
    let config_path = cli
        .config
        .clone()
        .unwrap_or_else(|| paths.config_path().to_path_buf());
    let config = Config::load(&config_path)?;

    if cli.headless_smoke {
        return run_headless_smoke(paths, config);
    }

    paths.ensure_dirs()?;
    let _log_guard = agam_core::init_tracing(Some(&paths.logs_dir), "info")?;

    // Single-instance check (keep guard alive for process lifetime).
    let _single_instance = SharedSingleInstanceGuard::acquire("app.agam.desktop")?;
    if !_single_instance.is_primary() {
        info!("another Agam instance is already running; exiting");
        return Ok(());
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let store = rt.block_on(Store::open(&paths.database_file))?;
    let catalog = ModelCatalog::embedded()?;
    let model_manager = ModelManager::new(paths.models_dir.clone(), catalog.clone())
        .ok()
        .map(Arc::new);
    let platform: Arc<dyn agam_platform::Platform> = Arc::from(agam_platform::create_platform()?);

    let asr_registry = default_asr_registry(&config, Some(Arc::clone(&platform)));
    let llm_registry = default_llm_registry(&config, Some(Arc::clone(&platform)));
    let engine_options = EngineOptions {
        meetings_dir: paths.data_dir.join("meetings"),
        post_insert_check_delay: Some(Duration::from_secs(2)),
        ..EngineOptions::default()
    };

    // Spawn the real AgamEngine actor on the multi-thread Tokio runtime.
    let (engine_handle, engine_task) = {
        let _guard = rt.enter();
        EngineBuilder::new(config.clone(), Arc::clone(&platform), store.clone())
            .asr_registry(asr_registry)
            .llm_registry(llm_registry)
            .options(engine_options)
            .spawn()
    };

    info!(
        ui_version = agam_ui::ui_version(),
        asr = %config.asr.default,
        llm = %config.llm.default,
        models = catalog.all().len(),
        "starting Agam desktop shell with AgamEngine"
    );

    let ui_config = UiConfig {
        open_hub_on_start: !cli.tray_only && (cli.open_hub || !cli.headless_smoke),
        asr_backends: available_asr_engines().into_iter().map(|e| e.id).collect(),
        llm_backends: available_llm_engines().into_iter().map(|e| e.id).collect(),
        ..UiConfig::default()
    };

    let app = UiApp::new(UiContext {
        ui_config,
        app_config: config,
        paths,
        engine: engine_handle.clone(),
        store,
        catalog,
        model_manager,
        platform: Some(platform),
        runtime: rt.handle().clone(),
    })?;

    let ui_result = app.run();

    // Ensure the engine actor shuts down cleanly after the UI event loop exits.
    rt.block_on(async {
        let _ = engine_handle
            .send(agam_engine::EngineCommand::Shutdown)
            .await;
        match tokio::time::timeout(Duration::from_secs(3), engine_task).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => warn!(error = %e, "engine task join error during shutdown"),
            Err(_) => warn!("engine task did not finish within shutdown timeout"),
        }
    });

    ui_result?;
    Ok(())
}

fn run_headless_smoke(paths: AppPaths, config: Config) -> anyhow::Result<()> {
    let _log_guard = agam_core::init_tracing(None, "warn")?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;

    let (schema_version, journal_mode, engine_status) = rt.block_on(async {
        let store = Store::open_in_memory().await?;
        let ver = store.schema_version().await?;
        let jm = store.journal_mode().await?;

        let platform: Arc<dyn agam_platform::Platform> =
            Arc::from(agam_platform::create_platform()?);
        let asr_registry = default_asr_registry(&config, Some(Arc::clone(&platform)));
        let llm_registry = default_llm_registry(&config, Some(Arc::clone(&platform)));
        let engine_options = EngineOptions {
            meetings_dir: paths.data_dir.join("meetings"),
            ..EngineOptions::default()
        };
        let (handle, task) = EngineBuilder::new(config.clone(), platform, store.clone())
            .asr_registry(asr_registry)
            .llm_registry(llm_registry)
            .options(engine_options)
            .spawn();
        let status = handle.status().await?;
        let _ = handle.send(agam_engine::EngineCommand::Shutdown).await;
        let _ = task.await;

        Ok::<_, agam_core::AgamError>((ver, jm, status))
    })?;

    let catalog = ModelCatalog::embedded()?;
    let icon_count = icons::validate_embedded_icons()?;
    let sound_count = sounds::validate_embedded_sounds()?;

    let summary = serde_json::json!({
        "status": "ok",
        "ui_version": agam_ui::ui_version(),
        "engine_wired": true,
        "engine_active_asr": engine_status.active_asr,
        "engine_active_llm": engine_status.active_llm,
        "asr_backends_available": available_asr_engines().len(),
        "llm_backends_available": available_llm_engines().len(),
        "config_asr_default": config.asr.default,
        "config_llm_default": config.llm.default,
        "config_dir": paths.config_dir.display().to_string(),
        "store_journal_mode": journal_mode,
        "store_schema_version": schema_version,
        "catalog_models": catalog.all().len(),
        "icons_validated": icon_count,
        "sounds_validated": sound_count,
    });
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}
