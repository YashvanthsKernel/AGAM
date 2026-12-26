pub mod gemini;
pub mod guardrails;
mod http_client;
pub mod off;
pub mod ollama;
pub mod openai_compat;
pub mod prompts;
pub mod registry;
pub mod rules;
pub mod secrets;

use agam_core::{AppCategory, AppContext, PolishStatus, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

pub use gemini::GeminiRefiner;
pub use guardrails::{MAX_LENGTH_DEVIATION_RATIO, MAX_POLISH_CHARS, MIN_POLISH_CHARS};
pub use off::OffRefiner;
pub use ollama::OllamaRefiner;
pub use openai_compat::OpenAiCompatRefiner;
pub use prompts::{PromptRenderer, resolve_tone, truncate_tail};
pub use registry::RefinerRegistry;
pub use rules::RulesRefiner;
pub use secrets::ApiKeyProvider;

/// Desired writing register for text refinement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ToneProfile {
    #[default]
    Neutral,
    Casual,
    Professional,
    Concise,
    Technical,
}

/// Request to clean up and refine raw dictated text.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefineRequest {
    pub raw_text: String,
    pub language: Option<String>,
    pub tone: ToneProfile,
    pub app_context: AppContext,
    pub category: AppCategory,
    pub dictionary_hints: Vec<String>,
    pub text_before_caret: Option<String>,
    pub timeout_ms: u64,
}

/// Output of text refinement.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefineResponse {
    pub text: String,
    pub engine: String,
    pub latency_ms: u64,
    pub used_fallback: bool,
}

/// Request to transform selected text according to a spoken or typed instruction.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolishRequest {
    pub selected_text: String,
    pub instruction: String,
    pub tone: ToneProfile,
    pub app_context: AppContext,
    pub timeout_ms: u64,
}

/// Output of a Polish transformation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolishResponse {
    pub status: PolishStatus,
    pub text: String,
    pub engine: String,
    pub latency_ms: u64,
}

/// Request to summarize a meeting transcript.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SummaryRequest {
    pub title: Option<String>,
    pub transcript: String,
    pub language: Option<String>,
    pub timeout_ms: u64,
}

/// Structured meeting summary output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SummaryResponse {
    pub overview: String,
    pub key_points: Vec<String>,
    pub action_items: Vec<String>,
    pub engine: String,
    pub latency_ms: u64,
}

/// Unified refinement/polish/summarization backend trait (rules, Ollama, OpenAI-compat, Gemini).
#[async_trait]
pub trait Refiner: Send + Sync {
    fn id(&self) -> &str;
    async fn is_available(&self) -> bool;
    async fn refine(&self, req: &RefineRequest) -> Result<RefineResponse>;
    async fn polish(&self, req: &PolishRequest) -> Result<PolishResponse>;
    async fn summarize(&self, req: &SummaryRequest) -> Result<SummaryResponse>;
}
