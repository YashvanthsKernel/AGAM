use std::sync::Arc;
use std::time::Instant;

use agam_core::{AgamError, GeminiConfig, Result};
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

pub const DEFAULT_GEMINI_BASE_URL: &str = "https://generativelanguage.googleapis.com";
const ENV_KEYS: &[&str] = &["AGAM_GEMINI_API_KEY", "GEMINI_API_KEY"];
const KEYRING_ACCOUNT: &str = "gemini_api_key";

#[derive(Serialize)]
struct GeminiRequest<'a> {
    contents: Vec<GeminiContent<'a>>,
}

#[derive(Serialize)]
struct GeminiContent<'a> {
    parts: Vec<GeminiPart<'a>>,
}

#[derive(Serialize)]
struct GeminiPart<'a> {
    text: &'a str,
}

#[derive(Deserialize)]
struct GeminiResponse {
    #[serde(default)]
    candidates: Vec<GeminiCandidate>,
}

#[derive(Deserialize)]
struct GeminiCandidate {
    content: Option<GeminiRespContent>,
}

#[derive(Deserialize)]
struct GeminiRespContent {
    #[serde(default)]
    parts: Vec<GeminiRespPart>,
}

#[derive(Deserialize)]
struct GeminiRespPart {
    #[serde(default)]
    text: String,
}

/// Google Gemini `generateContent` REST backend.
/// Sends the API key via the `x-goog-api-key` header (never in the URL query string).
pub struct GeminiRefiner {
    base_url: String,
    model: String,
    key_provider: Option<ApiKeyProvider>,
    client: Client,
    renderer: Arc<PromptRenderer>,
}

impl GeminiRefiner {
    pub fn new(cfg: &GeminiConfig, key_provider: Option<ApiKeyProvider>) -> Self {
        Self::with_base_url(DEFAULT_GEMINI_BASE_URL, &cfg.model, key_provider)
    }

    pub fn with_base_url(
        base_url: impl Into<String>,
        model: impl Into<String>,
        key_provider: Option<ApiKeyProvider>,
    ) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            model: model.into(),
            key_provider,
            client: build_http_client(),
            renderer: shared_renderer(),
        }
    }

    fn resolve_key(&self) -> Option<String> {
        resolve_api_key(self.key_provider.as_ref(), KEYRING_ACCOUNT, ENV_KEYS)
    }

    async fn generate(&self, prompt: &str, timeout_ms: u64) -> Result<String> {
        let api_key = self
            .resolve_key()
            .ok_or_else(|| AgamError::Llm("gemini API key not configured".into()))?;
        let url = format!(
            "{}/v1beta/models/{}:generateContent",
            self.base_url, self.model
        );
        let body = GeminiRequest {
            contents: vec![GeminiContent {
                parts: vec![GeminiPart { text: prompt }],
            }],
        };
        let client = self.client.clone();

        run_with_timeout(timeout_ms, async move {
            let resp = client
                .post(&url)
                .header("x-goog-api-key", api_key)
                .json(&body)
                .send()
                .await
                .map_err(|e| AgamError::Llm(format!("gemini request failed: {e}")))?;

            let status = resp.status();
            if !status.is_success() {
                return Err(AgamError::Llm(format!("gemini returned HTTP {status}")));
            }

            let parsed: GeminiResponse = resp
                .json()
                .await
                .map_err(|e| AgamError::Llm(format!("gemini invalid JSON: {e}")))?;
            parsed
                .candidates
                .into_iter()
                .find_map(|c| c.content)
                .and_then(|c| c.parts.into_iter().next())
                .map(|p| p.text)
                .ok_or_else(|| AgamError::Llm("gemini returned empty candidates".into()))
        })
        .await
    }
}

#[async_trait]
impl Refiner for GeminiRefiner {
    fn id(&self) -> &str {
        "gemini"
    }

    async fn is_available(&self) -> bool {
        self.resolve_key().is_some()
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
        match self.generate(&prompt, req.timeout_ms).await {
            Ok(content) => Ok(finalize_refine(self.id(), &req.raw_text, &content, start)),
            Err(e) => {
                tracing::warn!(error = %e, "gemini refine failed; falling back to input");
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
        match self.generate(&prompt, req.timeout_ms).await {
            Ok(content) => Ok(finalize_polish(
                self.id(),
                &req.selected_text,
                &content,
                start,
            )),
            Err(e) => {
                tracing::warn!(error = %e, "gemini polish failed");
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
        let content = self.generate(&prompt, req.timeout_ms).await?;
        Ok(parse_summary(self.id(), &content, start))
    }
}
