use agam_core::{AppPaths, Config};

fn main() -> anyhow::Result<()> {
    let _guard = agam_core::init_tracing(None, "info")?;
    let paths = AppPaths::discover()?;
    let config = Config::load(paths.config_path())?;
    tracing::info!(
        ui_version = agam_ui::ui_version(),
        asr = %config.asr.default,
        llm = %config.llm.default,
        "Agam desktop shell initialized"
    );
    Ok(())
}
