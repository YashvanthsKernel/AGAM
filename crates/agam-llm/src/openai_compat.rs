use std::sync::Arc;
use std::time::Instant;

use agam_core::{AgamError, OpenAiCompatConfig, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};

use crate::guardrails::validate_polish_request;
use crate::http_client::{
    build_http_client, error_polish, fallback_refine, finalize_polish, finalize_refine,
    parse_summary, run_with_timeout, status_polish,
};
use crate::prompts::{PromptRenderer, shared_renderer};
use crate::secrets::{ApiKeyProvider, resolve_api_key};
use crate::{
    PolishRequest, PolishResponse, RefineRequest, RefineResponse, Refiner, SummaryRequest,
    SummaryResponse,
};

const ENV_KEYS: &[&str] = &["AGAM_OPENAI_API_KEY", "OPENAI_API_KEY"];
const KEYRING_ACCOUNT: &str = "openai_compat_api_key";

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: Vec<ChatMessage<'a>>,
    temperature: f32,
}

#[derive(Serialize)]
struct ChatMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatChoiceMessage,
}

#[derive(Deserialize)]
struct ChatChoiceMessage {
    content: String,
}

/// OpenAI-compatible chat completions backend (`{base_url}/v1/chat/completions`).
/// Covers llama.cpp `llama-server`, Ollama `/v1`, OpenAI, Groq, and OpenRouter.
pub struct OpenAiCompatRefiner {
    id: String,
    endpoint: String,
    model: String,
    key_provider: Option<ApiKeyProvider>,
    keyring_account: String,
    client: Client,
    renderer: Arc<PromptRenderer>,
}

impl OpenAiCompatRefiner {
    pub fn new(cfg: &OpenAiCompatConfig, key_provider: Option<ApiKeyProvider>) -> Self {
        Self::with_id("openai_compat", &cfg.base_url, &cfg.model, key_provider)
    }

    pub fn with_id(
        id: impl Into<String>,
        base_url: &str,
        model: impl Into<String>,
        key_provider: Option<ApiKeyProvider>,
    ) -> Self {
        Self {
            id: id.into(),
            endpoint: normalize_chat_endpoint(base_url),
            model: model.into(),
            key_provider,
            keyring_account: KEYRING_ACCOUNT.to_string(),
            client: build_http_client(),
            renderer: shared_renderer(),
        }
    }

    fn resolve_key(&self) -> Option<String> {
        resolve_api_key(self.key_provider.as_ref(), &self.keyring_account, ENV_KEYS)
    }

    async fn chat(&self, prompt: &str, timeout_ms: u64) -> Result<String> {
        let body = ChatRequest {
            model: &self.model,
            messages: vec![ChatMessage {
                role: "user",
                content: prompt,
            }],
            temperature: 0.0,
        };
        let url = self.endpoint.clone();
        let api_key = self.resolve_key();
        let client = self.client.clone();

        run_with_timeout(timeout_ms, async move {
            let mut req = client.post(&url).json(&body);
            if let Some(key) = api_key {
                req = req.bearer_auth(key);
            }
            let resp = req
                .send()
                .await
                .map_err(|e| AgamError::Llm(format!("openai_compat request failed: {e}")))?;

            let status = resp.status();
            if !status.is_success() {
                return Err(AgamError::Llm(format!(
                    "openai_compat returned HTTP {status}"
                )));
            }

            let parsed: ChatResponse = resp
                .json()
                .await
                .map_err(|e| AgamError::Llm(format!("openai_compat invalid JSON: {e}")))?;
            parsed
                .choices
                .into_iter()
                .next()
                .map(|c| c.message.content)
                .ok_or_else(|| AgamError::Llm("openai_compat returned empty choices".into()))
        })
        .await
    }
}

/// Normalizes a base URL so both `https://api.openai.com` and `https://api.openai.com/v1`
/// resolve to `.../v1/chat/completions` without duplicating `/v1`.
fn normalize_chat_endpoint(base_url: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    if trimmed.ends_with("/v1/chat/completions") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/chat/completions")
    } else {
        format!("{trimmed}/v1/chat/completions")
    }
}

#[async_trait]
impl Refiner for OpenAiCompatRefiner {
    fn id(&self) -> &str {
        &self.id
    }

    async fn is_available(&self) -> bool {
        let is_local = self.endpoint.starts_with("http://127.0.0.1")
            || self.endpoint.starts_with("http://localhost");
        is_local || self.resolve_key().is_some()
    }

    async fn refine(&self, req: &RefineRequest) -> Result<RefineResponse> {
        let start = Instant::now();
        if req.raw_text.trim().is_empty() {
            return Ok(RefineResponse {
                text: String::new(),
                engine: self.id().to_string(),
                latency_ms: 0,
                used_fallback: false,
            });
        }
        let prompt = match self.renderer.render_refine(req) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(error = %e, "failed to render refine prompt");
                return Ok(fallback_refine(self.id(), &req.raw_text, start));
            }
        };
        match self.chat(&prompt, req.timeout_ms).await {
            Ok(content) => Ok(finalize_refine(self.id(), &req.raw_text, &content, start)),
            Err(e) => {
                tracing::warn!(error = %e, "openai_compat refine failed; falling back to input");
                Ok(fallback_refine(self.id(), &req.raw_text, start))
            }
        }
    }

    async fn polish(&self, req: &PolishRequest) -> Result<PolishResponse> {
        let start = Instant::now();
        if let Some(status) = validate_polish_request(req) {
            return Ok(status_polish(self.id(), status, &req.selected_text, start));
        }
        let prompt = self
            .renderer
            .render_polish(req)
            .map_err(|e| AgamError::Llm(format!("prompt render error: {e}")))?;
        match self.chat(&prompt, req.timeout_ms).await {
            Ok(content) => Ok(finalize_polish(
                self.id(),
                &req.selected_text,
                &content,
                start,
            )),
            Err(e) => {
                tracing::warn!(error = %e, "openai_compat polish failed");
                Ok(error_polish(self.id(), &req.selected_text, &e, start))
            }
        }
    }

    async fn summarize(&self, req: &SummaryRequest) -> Result<SummaryResponse> {
        let start = Instant::now();
        let prompt = self
            .renderer
            .render_summarize(req)
            .map_err(|e| AgamError::Llm(format!("prompt render error: {e}")))?;
        let content = self.chat(&prompt, req.timeout_ms).await?;
        Ok(parse_summary(self.id(), &content, start))
    }
}
