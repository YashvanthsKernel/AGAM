use std::time::Instant;

use agam_core::{PolishStatus, Result};
use async_trait::async_trait;

use crate::guardrails::validate_polish_request;
use crate::http_client::{elapsed_ms, status_polish};
use crate::{
    PolishRequest, PolishResponse, RefineRequest, RefineResponse, Refiner, SummaryRequest,
    SummaryResponse,
};

/// Deterministic zero-network fallback refiner.
/// Always available; performs lightweight whitespace normalization on `refine`,
/// returns [`PolishStatus::NoChanges`] for valid `polish` requests, and builds
/// a simple extractive summary for `summarize`.
#[derive(Debug, Default)]
pub struct RulesRefiner;

impl RulesRefiner {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Refiner for RulesRefiner {
    fn id(&self) -> &str {
        "rules"
    }

    async fn is_available(&self) -> bool {
        true
    }

    async fn refine(&self, req: &RefineRequest) -> Result<RefineResponse> {
        let start = Instant::now();
        let cleaned = req.raw_text.trim().to_string();
        Ok(RefineResponse {
            text: cleaned,
            engine: self.id().to_string(),
            latency_ms: elapsed_ms(start),
            used_fallback: false,
        })
    }

    async fn polish(&self, req: &PolishRequest) -> Result<PolishResponse> {
        let start = Instant::now();
        if let Some(status) = validate_polish_request(req) {
            return Ok(status_polish(self.id(), status, &req.selected_text, start));
        }
        Ok(status_polish(
            self.id(),
            PolishStatus::NoChanges,
            &req.selected_text,
            start,
        ))
    }

    async fn summarize(&self, req: &SummaryRequest) -> Result<SummaryResponse> {
        let start = Instant::now();
        let lines: Vec<&str> = req
            .transcript
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();

        let overview = if lines.is_empty() {
            String::new()
        } else {
            lines.iter().take(2).copied().collect::<Vec<_>>().join(" ")
        };

        let key_points: Vec<String> = lines.iter().take(5).map(|l| (*l).to_string()).collect();

        let action_items: Vec<String> = lines
            .iter()
            .filter(|l| {
                let lower = l.to_ascii_lowercase();
                lower.contains("todo")
                    || lower.contains("action:")
                    || lower.contains("will ")
                    || lower.contains("follow up")
            })
            .map(|l| (*l).to_string())
            .collect();

        Ok(SummaryResponse {
            overview,
            key_points,
            action_items,
            engine: self.id().to_string(),
            latency_ms: elapsed_ms(start),
        })
    }
}
