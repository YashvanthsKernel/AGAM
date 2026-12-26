pub mod config;
pub mod error;
pub mod logging;
pub mod paths;
pub mod types;

pub use config::{
    AppCategory, AsrConfig, AudioConfig, CloudAsrConfig, Config, GeminiConfig, HotkeyConfig,
    LlmConfig, OllamaConfig, OpenAiCompatConfig, RetentionPolicy,
};
pub use error::{AgamError, Result};
pub use logging::{LoggingGuard, init_tracing, init_tracing_with_options};
pub use paths::AppPaths;
pub use types::{
    AgamEvent, AppContext, BackendKind, DictationMode, DictationState, PasteOutcome, PolishStatus,
    TextBoxInfo,
};
