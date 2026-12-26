use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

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
    pub action_items: Vec<String>,
    pub engine: String,
}
