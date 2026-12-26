use std::time::Instant;

use agam_core::{PolishStatus, Result};
use async_trait::async_trait;

use crate::http_client::{elapsed_ms, status_polish};
use crate::{
    PolishRequest, PolishResponse, RefineRequest, RefineResponse, Refiner, SummaryRequest,
    SummaryResponse,
};

/// Pass-through disabled refiner that leaves dictated and selected text untouched.
#[derive(Debug, Default)]
pub struct OffRefiner;

impl OffRefiner {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Refiner for OffRefiner {
    fn id(&self) -> &str {
        "off"
    }

    async fn is_available(&self) -> bool {
        true
    }

    async fn refine(&self, req: &RefineRequest) -> Result<RefineResponse> {
        let start = Instant::now();
        Ok(RefineResponse {
            text: req.raw_text.clone(),
            engine: self.id().to_string(),
            latency_ms: elapsed_ms(start),
            used_fallback: false,
        })
    }

    async fn polish(&self, req: &PolishRequest) -> Result<PolishResponse> {
        let start = Instant::now();
        Ok(status_polish(
            self.id(),
            PolishStatus::NoChanges,
            &req.selected_text,
            start,
        ))
    }

    async fn summarize(&self, _req: &SummaryRequest) -> Result<SummaryResponse> {
        let start = Instant::now();
        Ok(SummaryResponse {
            overview: String::new(),
            key_points: Vec::new(),
            action_items: Vec::new(),
            engine: self.id().to_string(),
            latency_ms: elapsed_ms(start),
        })
    }
}
