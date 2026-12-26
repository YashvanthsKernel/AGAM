use agam_core::{AppPaths, Config};
use clap::{Parser, Subcommand};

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
}

fn main() -> anyhow::Result<()> {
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
    }
    Ok(())
}
