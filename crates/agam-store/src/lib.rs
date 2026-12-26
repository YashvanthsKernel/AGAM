use agam_core::{AppCategory, DictationMode, PasteOutcome, PolishStatus, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Persisted dictation history record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryRecord {
    pub id: String,
    pub created_at: DateTime<Utc>,
    pub mode: DictationMode,
    pub asr_text: String,
    pub cleaned_text: String,
    pub final_text: String,
    pub engine: String,
    pub llm_engine: String,
    pub app_name: String,
    pub app_category: AppCategory,
    pub language: Option<String>,
    pub audio_duration_ms: u64,
    pub lat_total_ms: u64,
    pub paste_outcome: PasteOutcome,
    pub word_count: u32,
}

/// Query filter for listing dictation history.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HistoryFilter {
    pub query: Option<String>,
    pub app_name: Option<String>,
    pub mode: Option<DictationMode>,
    pub since: Option<DateTime<Utc>>,
    pub until: Option<DateTime<Utc>>,
    pub offset: u64,
    pub limit: u64,
}

/// Paginated history query result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryPage {
    pub items: Vec<HistoryRecord>,
    pub total: u64,
    pub offset: u64,
    pub limit: u64,
}

/// Persisted scratchpad note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteRecord {
    pub id: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
}

/// Persisted Polish mode invocation log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolishRecord {
    pub id: String,
    pub created_at: DateTime<Utc>,
    pub status: PolishStatus,
    pub instruction: String,
    pub input_text: String,
    pub output_text: String,
    pub engine: String,
    pub app_name: String,
    pub latency_ms: u64,
}

/// Known speaker profile for meeting diarization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeakerRecord {
    pub id: String,
    pub label: String,
    pub is_self: bool,
    pub created_at: DateTime<Utc>,
}

/// Single diarized utterance belonging to a meeting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingSegment {
    pub id: String,
    pub meeting_id: String,
    pub speaker_id: Option<String>,
    pub speaker_label: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// Persisted meeting metadata and optional summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingRecord {
    pub id: String,
    pub title: String,
    pub app_name: Option<String>,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub duration_ms: u64,
    pub summary_overview: Option<String>,
    pub action_items: Vec<String>,
}

/// Daily aggregated usage statistics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DailyStats {
    pub date: String,
    pub dictations: u64,
    pub total_words: u64,
    pub total_audio_ms: u64,
    pub avg_wpm: f32,
    pub avg_latency_ms: f32,
}

/// Persistence interface backed by SQLite (`rusqlite`).
pub trait Store: Send + Sync {
    fn insert_history(&self, record: &HistoryRecord) -> Result<()>;
    fn list_history(&self, filter: &HistoryFilter) -> Result<HistoryPage>;
    fn delete_history(&self, id: &str) -> Result<bool>;
    fn purge_older_than(&self, cutoff: DateTime<Utc>) -> Result<u64>;

    fn upsert_note(&self, note: &NoteRecord) -> Result<()>;
    fn list_notes(&self, limit: u64) -> Result<Vec<NoteRecord>>;
    fn delete_note(&self, id: &str) -> Result<bool>;

    fn insert_polish(&self, record: &PolishRecord) -> Result<()>;
    fn list_polish(&self, limit: u64) -> Result<Vec<PolishRecord>>;

    fn upsert_meeting(&self, meeting: &MeetingRecord) -> Result<()>;
    fn append_meeting_segment(&self, segment: &MeetingSegment) -> Result<()>;
    fn list_meetings(&self, limit: u64) -> Result<Vec<MeetingRecord>>;
    fn get_meeting_segments(&self, meeting_id: &str) -> Result<Vec<MeetingSegment>>;

    fn upsert_speaker(&self, speaker: &SpeakerRecord) -> Result<()>;
    fn list_speakers(&self) -> Result<Vec<SpeakerRecord>>;

    fn daily_stats(&self, days: u32) -> Result<Vec<DailyStats>>;
}
