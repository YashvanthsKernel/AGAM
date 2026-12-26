use agam_core::Result;
use agam_llm::{Refiner, SummaryRequest};

use crate::{DiarizedSegment, MeetingSummary};

/// Format diarized segments into a timestamped, speaker-attributed transcript string for LLM input.
pub fn format_transcript_for_llm(segments: &[DiarizedSegment]) -> String {
    let mut out = String::new();
    for seg in segments {
        let secs = seg.start_ms / 1_000;
        let mins = secs / 60;
        let rem_secs = secs % 60;
        out.push_str(&format!(
            "[{mins:02}:{rem_secs:02}] {}: {}\n",
            seg.speaker_label, seg.text
        ));
    }
    out
}

/// Extract decision-like statements from summary key points.
pub fn extract_decisions(key_points: &[String]) -> Vec<String> {
    let markers = [
        "decided",
        "decision",
        "agreed",
        "approved",
        "chose",
        "confirmed",
    ];
    key_points
        .iter()
        .filter(|pt| {
            let lower = pt.to_ascii_lowercase();
            markers.iter().any(|m| lower.contains(m))
        })
        .cloned()
        .collect()
}

/// Summarize a speaker-attributed meeting transcript using an [`agam_llm::Refiner`].
pub async fn summarize_meeting(
    refiner: &dyn Refiner,
    meeting_id: impl Into<String>,
    title: Option<String>,
    language: Option<String>,
    segments: &[DiarizedSegment],
    timeout_ms: u64,
) -> Result<MeetingSummary> {
    let transcript = format_transcript_for_llm(segments);
    let resp = refiner
        .summarize(&SummaryRequest {
            title,
            transcript,
            language,
            timeout_ms,
        })
        .await?;

    let decisions = extract_decisions(&resp.key_points);
    Ok(MeetingSummary {
        meeting_id: meeting_id.into(),
        overview: resp.overview,
        key_points: resp.key_points,
        decisions,
        action_items: resp.action_items,
        engine: resp.engine,
    })
}
