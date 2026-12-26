use std::fs;
use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{fmt, EnvFilter};

use crate::error::{AgamError, Result};

/// Keeps the non-blocking file appender worker thread alive for the process lifetime.
pub struct LoggingGuard {
    _file_guard: Option<WorkerGuard>,
}

/// Initialize structured tracing with stderr output and optional daily rolling file logs.
pub fn init_tracing(log_dir: Option<&Path>, default_filter: &str) -> Result<LoggingGuard> {
    let env_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_filter));

    let stderr_layer = fmt::layer()
        .with_writer(std::io::stderr)
        .with_target(true)
        .with_ansi(true);

    if let Some(dir) = log_dir {
        fs::create_dir_all(dir)?;
        let file_appender = tracing_appender::rolling::daily(dir, "agam.log");
        let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);
        let file_layer = fmt::layer()
            .with_writer(non_blocking)
            .with_target(true)
            .with_ansi(false);

        tracing_subscriber::registry()
            .with(env_filter)
            .with(stderr_layer)
            .with(file_layer)
            .try_init()
            .map_err(|e| AgamError::Other(format!("failed to initialize tracing: {e}")))?;

        Ok(LoggingGuard {
            _file_guard: Some(guard),
        })
    } else {
        tracing_subscriber::registry()
            .with(env_filter)
            .with(stderr_layer)
            .try_init()
            .map_err(|e| AgamError::Other(format!("failed to initialize tracing: {e}")))?;

        Ok(LoggingGuard { _file_guard: None })
    }
}
