use std::sync::Arc;
use std::time::{Duration, Instant};

use agam_core::{AgamError, OllamaConfig, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};

use crate::guardrails::validate_polish_request;
use crate::http_client::{
    build_http_client, error_polish, fallback_refine, finalize_polish, finalize_refine,
    parse_summary, run_with_timeout, status_polish,
};
use crate::prompts::{PromptRenderer, shared_renderer};
use crate::{
    PolishRequest, PolishResponse, RefineRequest, RefineResponse, Refiner, SummaryRequest,
    SummaryResponse,
};

#[derive(Serialize)]
struct OllamaChatRequest<'a> {
    model: &'a str,
    stream: bool,
    messages: Vec<OllamaMessage<'a>>,
}

#[derive(Serialize)]
struct OllamaMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Deserialize)]
struct OllamaChatResponse {
    message: OllamaResponseMessage,
}

#[derive(Deserialize)]
struct OllamaResponseMessage {
    content: String,
}

/// Local Ollama backend calling `POST {base_url}/api/chat`.
pub struct OllamaRefiner {
    base_url: String,
    model: String,
    client: Client,
    renderer: Arc<PromptRenderer>,
}

impl OllamaRefiner {
    pub fn new(cfg: &OllamaConfig) -> Self {
        Self {
            base_url: cfg.base_url.trim_end_matches('/').to_string(),
            model: cfg.model.clone(),
            client: build_http_client(),
            renderer: shared_renderer(),
        }
    }

    pub fn with_endpoint(base_url: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            model: model.into(),
            client: build_http_client(),
            renderer: shared_renderer(),
        }
    }

    async fn chat(&self, prompt: &str, timeout_ms: u64) -> Result<String> {
        let url = format!("{}/api/chat", self.base_url);
        let body = OllamaChatRequest {
            model: &self.model,
            stream: false,
            messages: vec![OllamaMessage {
                role: "user",
                content: prompt,
            }],
        };
        let client = self.client.clone();

        run_with_timeout(timeout_ms, async move {
            let resp = client
                .post(&url)
                .json(&body)
                .send()
                .await
                .map_err(|e| AgamError::Llm(format!("ollama request failed: {e}")))?;

            let status = resp.status();
            if !status.is_success() {
                return Err(AgamError::Llm(format!("ollama returned HTTP {status}")));
            }

            let parsed: OllamaChatResponse = resp
                .json()
                .await
                .map_err(|e| AgamError::Llm(format!("ollama invalid JSON: {e}")))?;
            Ok(parsed.message.content)
        })
        .await
    }
}

#[async_trait]
impl Refiner for OllamaRefiner {
    fn id(&self) -> &str {
        "ollama"
    }

    async fn is_available(&self) -> bool {
        let url = format!("{}/api/tags", self.base_url);
        self.client
            .get(&url)
            .timeout(Duration::from_secs(1))
            .send()
            .await
            .is_ok_and(|r| r.status().is_success())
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
                tracing::warn!(error = %e, "ollama refine failed; falling back to input");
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
                tracing::warn!(error = %e, "ollama polish failed");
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
