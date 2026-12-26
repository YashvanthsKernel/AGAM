pub mod detect;
pub mod diarize;
pub mod export;
pub mod recorder;
pub mod summary;
pub mod transcribe;

use agam_asr::{AsrOptions, SpeechEngine};
use agam_core::Result;
use agam_llm::Refiner;
use agam_store::{MeetingRecord, MeetingSegment as StoreSegment, Store};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub use detect::{
    DetectedMeeting, MeetingApp, MeetingDetector, ProcessObservation, classify_meeting_app,
};
pub use diarize::{
    AcousticEmbedder, DiarizationConfig, Diarizer, LabeledTurn, SpeakerEmbedder, SpeakerProfile,
    SpeechTurn, cosine_similarity, decode_embedding, encode_embedding, l2_normalize,
    segment_speech_turns,
};
pub use export::{ExportMetadata, export_markdown, format_timestamp, summary_to_markdown};
pub use recorder::{AudioChannel, ChunkMeta, ChunkedRecorder, RecorderConfig, SessionManifest};
pub use summary::{extract_decisions, format_transcript_for_llm, summarize_meeting};
pub use transcribe::transcribe_turns;

/// Lifecycle state of a meeting recording session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MeetingState {
    #[default]
    Idle,
    Detected,
    Recording,
    Paused,
    Processing,
    Completed,
    Failed,
}

/// Active or completed meeting session snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingSessionInfo {
    pub id: String,
    pub title: String,
    pub app_name: Option<String>,
    pub state: MeetingState,
    pub started_at: Option<DateTime<Utc>>,
    pub duration_ms: u64,
    pub segment_count: u64,
}

/// Live or finalized speaker-attributed transcript segment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiarizedSegment {
    pub speaker_id: Option<String>,
    pub speaker_label: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub is_self: bool,
}

/// Structured summary generated for a completed meeting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingSummary {
    pub meeting_id: String,
    pub overview: String,
    pub key_points: Vec<String>,
    #[serde(default)]
    pub decisions: Vec<String>,
    pub action_items: Vec<String>,
    pub engine: String,
}

impl MeetingSummary {
    /// Render this summary to clean Markdown.
    pub fn to_markdown(&self) -> String {
        summary_to_markdown(self)
    }
}

/// Output produced by [`finalize_meeting`].
#[derive(Debug, Clone)]
pub struct FinalizedMeeting {
    pub meeting_id: String,
    pub segments: Vec<DiarizedSegment>,
    pub summary: MeetingSummary,
    pub markdown: String,
    pub speakers: Vec<SpeakerProfile>,
}

/// Run the full post-recording meeting pipeline and persist results to `store`:
/// 1. Load known speaker voiceprint embeddings from `store`.
/// 2. Diarize dual-channel audio (`mic` = `"You"`, `loopback` = clustered remote speakers).
/// 3. Persist newly discovered speakers and updated voiceprint embeddings.
/// 4. Transcribe each diarized turn via `asr`.
/// 5. Summarize via `refiner`.
/// 6. Persist meeting metadata, segments, summary markdown, and return exported Markdown.
#[allow(clippy::too_many_arguments)]
pub async fn finalize_meeting<E: SpeakerEmbedder>(
    store: &Store,
    recorder: &mut ChunkedRecorder,
    diarizer: &Diarizer<E>,
    asr: &dyn SpeechEngine,
    refiner: &dyn Refiner,
    asr_opts: &AsrOptions,
    summary_timeout_ms: u64,
) -> Result<FinalizedMeeting> {
    let manifest = if matches!(
        recorder.state(),
        MeetingState::Recording | MeetingState::Paused
    ) {
        recorder.stop()?
    } else {
        recorder.manifest().clone()
    };

    let mic = recorder.load_channel_audio(AudioChannel::Mic)?;
    let loopback = recorder.load_channel_audio(AudioChannel::Loopback)?;
    let duration_ms = recorder.duration_ms();

    let stored_speakers = store.list_speakers().await?;
    let mut known_profiles: Vec<SpeakerProfile> = stored_speakers
        .into_iter()
        .map(|s| {
            let is_self = s.label == diarizer.config().self_label;
            let embedding = s
                .embedding
                .as_deref()
                .and_then(decode_embedding)
                .unwrap_or_default();
            SpeakerProfile {
                id: Some(s.id),
                label: s.label,
                is_self,
                embedding,
                sample_count: 1,
            }
        })
        .collect();

    if !known_profiles.iter().any(|s| s.is_self) {
        let self_id = store
            .create_speaker(diarizer.config().self_label, None)
            .await?;
        known_profiles.push(SpeakerProfile {
            id: Some(self_id),
            label: diarizer.config().self_label.to_string(),
            is_self: true,
            embedding: Vec::new(),
            sample_count: 0,
        });
    }

    let (mut turns, mut speakers) =
        diarizer.diarize(&mic, &loopback, manifest.sample_rate, known_profiles)?;

    // Persist any newly enrolled speakers or refreshed embeddings.
    let mut label_to_id = std::collections::HashMap::new();
    for profile in &mut speakers {
        let emb_bytes = if profile.embedding.is_empty() {
            None
        } else {
            Some(encode_embedding(&profile.embedding))
        };
        if let Some(id) = profile.id {
            if !profile.is_self && emb_bytes.is_some() {
                store.update_speaker_embedding(id, emb_bytes).await?;
            }
            label_to_id.insert(profile.label.clone(), id);
        } else {
            let id = store.create_speaker(&profile.label, emb_bytes).await?;
            profile.id = Some(id);
            label_to_id.insert(profile.label.clone(), id);
        }
    }

    for turn in &mut turns {
        if let Some(&id) = label_to_id.get(&turn.speaker_label) {
            turn.speaker_id = Some(id.to_string());
        }
    }

    let segments = transcribe_turns(asr, &turns, manifest.sample_rate, asr_opts).await?;

    let summary = summarize_meeting(
        refiner,
        &manifest.meeting_id,
        Some(manifest.title.clone()),
        asr_opts.language.clone(),
        &segments,
        summary_timeout_ms,
    )
    .await?;

    let started_at = DateTime::<Utc>::from_timestamp_millis(manifest.started_at_ms)
        .unwrap_or(DateTime::<Utc>::UNIX_EPOCH);
    let summary_md = summary.to_markdown();
    let audio_path = recorder.session_dir().to_string_lossy().to_string();

    store
        .create_meeting(MeetingRecord {
            id: manifest.meeting_id.clone(),
            title: manifest.title.clone(),
            started_at: manifest.started_at_ms,
            ended_at: manifest.stopped_at_ms,
            audio_path: Some(audio_path),
            summary_md: Some(summary_md.clone()),
            language: asr_opts.language.clone(),
        })
        .await?;

    for seg in &segments {
        let speaker_id = seg
            .speaker_id
            .as_deref()
            .and_then(|s| s.parse::<i64>().ok());
        store
            .add_meeting_segment(StoreSegment {
                id: 0,
                meeting_id: manifest.meeting_id.clone(),
                start_ms: seg.start_ms as i64,
                end_ms: seg.end_ms as i64,
                speaker_id,
                text: seg.text.clone(),
            })
            .await?;
    }

    let markdown = export_markdown(
        &ExportMetadata {
            title: manifest.title,
            started_at,
            duration_ms,
            app_name: manifest.app_name,
        },
        &segments,
        Some(&summary),
    );

    Ok(FinalizedMeeting {
        meeting_id: manifest.meeting_id,
        segments,
        summary,
        markdown,
        speakers,
    })
}
