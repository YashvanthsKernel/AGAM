use std::time::{Duration, Instant};

use agam_core::{AgamError, PolishStatus, Result};
use reqwest::Client;
use serde::Deserialize;

use crate::guardrails::{
    MAX_LENGTH_DEVIATION_RATIO, is_no_change, map_polish_error, strip_code_fences,
    strip_thinking_tags, within_length_guardrail,
};
use crate::{PolishResponse, RefineResponse, SummaryResponse};

pub fn build_http_client() -> Client {
    Client::builder()
        .pool_idle_timeout(Duration::from_secs(60))
        .build()
        .unwrap_or_else(|_| Client::new())
}

pub fn elapsed_ms(start: Instant) -> u64 {
    start.elapsed().as_millis().min(u64::MAX as u128) as u64
}

pub async fn run_with_timeout<F, T>(timeout_ms: u64, fut: F) -> Result<T>
where
    F: std::future::Future<Output = Result<T>>,
{
    let dur = Duration::from_millis(timeout_ms.max(1));
    tokio::time::timeout(dur, fut)
        .await
        .map_err(|_| AgamError::Timeout(timeout_ms))?
}

/// Applies the ±40% length-deviation guardrail and returns a [`RefineResponse`].
/// If the LLM output fails the guardrail, returns `input` with `used_fallback = true`.
pub fn finalize_refine(
    engine: &str,
    input: &str,
    raw_llm_output: &str,
    start: Instant,
) -> RefineResponse {
    let cleaned = strip_thinking_tags(raw_llm_output);
    let latency_ms = elapsed_ms(start);
    if within_length_guardrail(input, &cleaned, MAX_LENGTH_DEVIATION_RATIO) {
        RefineResponse {
            text: cleaned,
            engine: engine.to_string(),
            latency_ms,
            used_fallback: false,
        }
    } else {
        tracing::warn!(
            engine,
            in_chars = input.trim().chars().count(),
            out_chars = cleaned.chars().count(),
            "llm refine output exceeded +/-40% length guardrail; falling back to input"
        );
        RefineResponse {
            text: input.to_string(),
            engine: engine.to_string(),
            latency_ms,
            used_fallback: true,
        }
    }
}

pub fn fallback_refine(engine: &str, input: &str, start: Instant) -> RefineResponse {
    RefineResponse {
        text: input.to_string(),
        engine: engine.to_string(),
        latency_ms: elapsed_ms(start),
        used_fallback: true,
    }
}

pub fn finalize_polish(
    engine: &str,
    selected_text: &str,
    raw_llm_output: &str,
    start: Instant,
) -> PolishResponse {
    let cleaned = strip_thinking_tags(raw_llm_output);
    let status = if cleaned.is_empty() || is_no_change(selected_text, &cleaned) {
        PolishStatus::NoChanges
    } else {
        PolishStatus::Succeeded
    };
    let text = if status == PolishStatus::NoChanges {
        selected_text.to_string()
    } else {
        cleaned
    };
    PolishResponse {
        status,
        text,
        engine: engine.to_string(),
        latency_ms: elapsed_ms(start),
    }
}

pub fn error_polish(
    engine: &str,
    selected_text: &str,
    err: &AgamError,
    start: Instant,
) -> PolishResponse {
    PolishResponse {
        status: map_polish_error(err),
        text: selected_text.to_string(),
        engine: engine.to_string(),
        latency_ms: elapsed_ms(start),
    }
}

pub fn status_polish(
    engine: &str,
    status: PolishStatus,
    text: &str,
    start: Instant,
) -> PolishResponse {
    PolishResponse {
        status,
        text: text.to_string(),
        engine: engine.to_string(),
        latency_ms: elapsed_ms(start),
    }
}

#[derive(Deserialize)]
struct RawSummary {
    #[serde(default)]
    overview: String,
    #[serde(default)]
    key_points: Vec<String>,
    #[serde(default)]
    action_items: Vec<String>,
}

/// Parses a structured JSON meeting summary returned by an LLM, with a graceful
/// plain-text fallback when the model emits unstructured prose.
pub fn parse_summary(engine: &str, raw_llm_output: &str, start: Instant) -> SummaryResponse {
    let stripped = strip_code_fences(&strip_thinking_tags(raw_llm_output));
    let latency_ms = elapsed_ms(start);

    if let Ok(parsed) = serde_json::from_str::<RawSummary>(&stripped)
        && (!parsed.overview.trim().is_empty()
            || !parsed.key_points.is_empty()
            || !parsed.action_items.is_empty())
    {
        return SummaryResponse {
            overview: parsed.overview.trim().to_string(),
            key_points: parsed
                .key_points
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            action_items: parsed
                .action_items
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            engine: engine.to_string(),
            latency_ms,
        };
    }

    SummaryResponse {
        overview: stripped,
        key_points: Vec::new(),
        action_items: Vec::new(),
        engine: engine.to_string(),
        latency_ms,
    }
}
