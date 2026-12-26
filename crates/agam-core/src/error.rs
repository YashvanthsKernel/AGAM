use thiserror::Error;

/// Shared error type for Agam crates.
#[derive(Debug, Error)]
pub enum AgamError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("audio error: {0}")]
    Audio(String),

    #[error("asr error: {0}")]
    Asr(String),

    #[error("llm error: {0}")]
    Llm(String),

    #[error("text processing error: {0}")]
    Text(String),

    #[error("platform error: {0}")]
    Platform(String),

    #[error("storage error: {0}")]
    Store(String),

    #[error("model error: {0}")]
    Model(String),

    #[error("meeting error: {0}")]
    Meeting(String),

    #[error("permission denied: {0}")]
    PermissionDenied(String),

    #[error("operation timed out after {0} ms")]
    Timeout(u64),

    #[error("operation cancelled")]
    Cancelled,

    #[error("not supported: {0}")]
    NotSupported(String),

    #[error("invalid state transition: {0}")]
    InvalidState(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("toml deserialize error: {0}")]
    TomlDe(#[from] toml::de::Error),

    #[error("toml serialize error: {0}")]
    TomlSer(#[from] toml::ser::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("{0}")]
    Other(String),
}

pub type Result<T, E = AgamError> = std::result::Result<T, E>;
