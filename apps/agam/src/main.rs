#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agam_core::{AppPaths, Config};
use agam_engine::{
    EngineBuilder, EngineOptions, available_asr_engines, available_llm_engines,
    default_asr_registry_with_models_dir, default_llm_registry,
};
use agam_models::{ModelCatalog, ModelManager};
use agam_platform::os::shared::SharedSingleInstanceGuard;
use agam_platform::{LifecycleEvent, SingleInstanceGuard};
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

    /// Override root directory for isolated config, data, models, logs, and cache.
    #[arg(long)]
    data_dir: Option<PathBuf>,

    /// Override path to config.toml.
    #[arg(long)]
    config: Option<PathBuf>,
}

fn wants_console_output() -> bool {
    std::env::args_os().skip(1).any(|arg| {
        matches!(
            arg.to_str(),
            Some("--headless-smoke" | "-h" | "--help" | "-V" | "--version")
        )
    })
}

/// Apply an explicit `--config <path>` override to `paths` so every runtime save
/// writes back to that file instead of leaking into the default config directory.
fn apply_config_override(paths: &mut AppPaths, explicit: Option<&std::path::Path>) -> PathBuf {
    if let Some(cfg_path) = explicit {
        if let Some(parent) = cfg_path.parent()
            && !parent.as_os_str().is_empty()
        {
            paths.config_dir = parent.to_path_buf();
        }
        paths.config_file = cfg_path.to_path_buf();
        cfg_path.to_path_buf()
    } else {
        paths.config_path().to_path_buf()
    }
}

fn main() -> anyhow::Result<()> {
    // Attach to parent console only for explicit CLI invocations so GUI launches spawn zero terminal.
    let cli_console = wants_console_output();
    if cli_console {
        let _ = agam_platform::attach_parent_console();
    }

    let cli = Cli::parse();
    let mut paths = match &cli.data_dir {
        Some(root) => AppPaths::from_data_dir(root),
        None => AppPaths::discover()?,
    };
    let config_path = apply_config_override(&mut paths, cli.config.as_deref());
    let config = Config::load(&config_path)?;

    if cli.headless_smoke {
        return run_headless_smoke(paths, config);
    }

    paths.ensure_dirs()?;
    let _log_guard = agam_core::init_tracing_with_options(Some(&paths.logs_dir), "info", false)?;

    // Single-instance check (keep guard alive for process lifetime).
    let _single_instance = SharedSingleInstanceGuard::acquire("app.agam.desktop")?;
    if !_single_instance.is_primary() {
        if !cli.tray_only {
            let signaled = agam_platform::signal_existing_instance_show_hub();
            info!(
                signaled,
                "another Agam instance is already running; exiting"
            );
        } else {
            info!("another Agam instance is already running (tray-only); exiting");
        }
        return Ok(());
    }

    // Hidden top-level broadcast & IPC listener window (NOT HWND_MESSAGE).
    let mut lifecycle = agam_platform::start_lifecycle_listener()?;
    let lifecycle_rx = lifecycle.subscribe();
    let mut lifecycle_hotkey_rx = lifecycle.subscribe();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let store = rt.block_on(Store::open(&paths.database_file))?;
    let catalog = ModelCatalog::embedded()?;
    let model_manager = ModelManager::new(paths.models_dir.clone(), catalog.clone())
        .ok()
        .map(Arc::new);
    let platform: Arc<dyn agam_platform::Platform> = Arc::from(agam_platform::create_platform()?);

    // Re-arm Windows keyboard hook and clear stuck modifiers across sleep/resume and lock/unlock.
    {
        let plat_for_lifecycle = Arc::clone(&platform);
        rt.spawn(async move {
            loop {
                match lifecycle_hotkey_rx.recv().await {
                    Ok(
                        LifecycleEvent::PowerSuspend
                        | LifecycleEvent::PowerResume
                        | LifecycleEvent::SessionLock
                        | LifecycleEvent::SessionUnlock,
                    ) => {
                        plat_for_lifecycle.reset_hotkeys_and_rearm();
                    }
                    Ok(LifecycleEvent::ExplicitQuit)
                    | Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                }
            }
        });
    }

    let asr_registry = default_asr_registry_with_models_dir(
        &config,
        &paths.models_dir,
        Some(Arc::clone(&platform)),
    );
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
        lifecycle_rx: Some(lifecycle_rx),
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

    lifecycle.stop();
    ui_result?;
    Ok(())
}

fn run_headless_smoke(paths: AppPaths, config: Config) -> anyhow::Result<()> {
    let _log_guard = agam_core::init_tracing_with_options(None, "warn", true)?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;

    let (schema_version, journal_mode, engine_status) = rt.block_on(async {
        let store = Store::open_in_memory().await?;
        let ver = store.schema_version().await?;
        let jm = store.journal_mode().await?;

        let platform: Arc<dyn agam_platform::Platform> =
            Arc::from(agam_platform::create_platform()?);
        let asr_registry = default_asr_registry_with_models_dir(
            &config,
            &paths.models_dir,
            Some(Arc::clone(&platform)),
        );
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
        "asr_available": engine_status.asr_available,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_config_override_updates_paths() {
        let mut paths = AppPaths::from_data_dir(std::path::Path::new("D:/tmp/agam-data"));
        let override_path = std::path::Path::new("D:/tmp/custom/my-config.toml");
        let resolved = apply_config_override(&mut paths, Some(override_path));
        assert_eq!(resolved, override_path);
        assert_eq!(paths.config_file, override_path);
        assert_eq!(paths.config_dir, std::path::Path::new("D:/tmp/custom"));
    }

    #[test]
    fn no_config_override_keeps_default_path() {
        let mut paths = AppPaths::from_data_dir(std::path::Path::new("D:/tmp/agam-data"));
        let expected = paths.config_path().to_path_buf();
        let resolved = apply_config_override(&mut paths, None);
        assert_eq!(resolved, expected);
        assert_eq!(paths.config_file, expected);
    }
}
