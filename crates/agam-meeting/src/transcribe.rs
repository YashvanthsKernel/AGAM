use agam_asr::{AsrOptions, SpeechEngine};
use agam_core::Result;

use crate::DiarizedSegment;
use crate::diarize::LabeledTurn;

/// Transcribe each diarized speech turn with `engine`, returning finalized segments.
///
/// Empty/whitespace-only transcripts are skipped while preserving timestamps and speaker
/// attribution for every non-empty turn.
pub async fn transcribe_turns(
    engine: &dyn SpeechEngine,
    turns: &[LabeledTurn],
    sample_rate: u32,
    opts: &AsrOptions,
) -> Result<Vec<DiarizedSegment>> {
    let mut segments = Vec::with_capacity(turns.len());
    for turn in turns {
        if turn.samples.is_empty() {
            continue;
        }
        let transcript = engine.transcribe(&turn.samples, sample_rate, opts).await?;
        let text = transcript.text.trim();
        if text.is_empty() {
            continue;
        }
        segments.push(DiarizedSegment {
            speaker_id: turn.speaker_id.clone(),
            speaker_label: turn.speaker_label.clone(),
            start_ms: turn.start_ms,
            end_ms: turn.end_ms,
            text: text.to_string(),
            is_self: turn.is_self,
        });
    }
    Ok(segments)
}
