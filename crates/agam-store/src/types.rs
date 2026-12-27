use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Baseline manual typing speed (words per minute) used to estimate time saved.
pub const BASELINE_TYPING_WPM: f64 = 40.0;

/// Current Unix timestamp in milliseconds.
pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

/// Convert a `DateTime<Utc>` to Unix epoch milliseconds.
pub fn dt_to_ms(dt: DateTime<Utc>) -> i64 {
    dt.timestamp_millis()
}

/// Convert Unix epoch milliseconds to `DateTime<Utc>`.
pub fn ms_to_dt(ms: i64) -> DateTime<Utc> {
    Utc.timestamp_millis_opt(ms)
        .single()
        .unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
}

/// Format a Unix epoch millisecond timestamp as a local calendar day (`YYYY-MM-DD`).
///
/// Matches `stats_streak_days` and `stats_totals` so local midnight transitions stay consistent.
pub fn day_string_from_ms(ms: i64) -> String {
    ms_to_dt(ms)
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d")
        .to_string()
}

/// Count whitespace-delimited words in text.
pub fn count_words(text: &str) -> i64 {
    text.split_whitespace().count() as i64
}

/// Estimate seconds saved relative to typing at `BASELINE_TYPING_WPM`.
pub fn estimate_time_saved_s(words: i64, duration_ms: i64, speech_ms: i64) -> i64 {
    if words <= 0 {
        return 0;
    }
    let typing_s = (words as f64) * 60.0 / BASELINE_TYPING_WPM;
    let active_ms = if duration_ms > 0 {
        duration_ms
    } else {
        speech_ms.max(0)
    };
    let dictation_s = (active_ms as f64) / 1000.0;
    (typing_s - dictation_s).max(0.0).round() as i64
}

/// Persisted dictation history record matching the `history` SQLite table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRecord {
    /// UUIDv7 string identifier. If empty on insert, a new UUIDv7 is generated.
    pub id: String,
    /// Creation time as Unix epoch milliseconds.
    pub created_at: i64,
    pub app: String,
    pub window_title: Option<String>,
    pub url: Option<String>,
    pub language: Option<String>,
    pub asr_engine: String,
    pub llm_engine: String,
    pub asr_text: String,
    pub cleaned_text: String,
    pub final_text: String,
    pub edited_text: Option<String>,
    pub status: String,
    pub duration_ms: i64,
    pub speech_ms: i64,
    pub words: i64,
    pub lat_asr_ms: i64,
    pub lat_llm_ms: i64,
    pub lat_total_ms: i64,
    pub audio_opus: Option<Vec<u8>>,
    pub archived: bool,
}

impl HistoryRecord {
    /// Construct a new history record with a fresh UUIDv7 and current timestamp.
    pub fn new(asr_text: impl Into<String>, final_text: impl Into<String>) -> Self {
        let asr_text = asr_text.into();
        let final_text = final_text.into();
        let cleaned_text = final_text.clone();
        let words = count_words(&final_text);
        Self {
            id: Uuid::now_v7().to_string(),
            created_at: now_ms(),
            app: String::new(),
            window_title: None,
            url: None,
            language: None,
            asr_engine: String::new(),
            llm_engine: String::new(),
            asr_text,
            cleaned_text,
            final_text,
            edited_text: None,
            status: "pasted".to_string(),
            duration_ms: 0,
            speech_ms: 0,
            words,
            lat_asr_ms: 0,
            lat_llm_ms: 0,
            lat_total_ms: 0,
            audio_opus: None,
            archived: false,
        }
    }
}

/// Filter and pagination parameters for listing/searching dictation history.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HistoryFilter {
    /// Optional full-text search query (safely escaped for FTS5 `MATCH`).
    pub query: Option<String>,
    /// Optional exact application filter.
    pub app: Option<String>,
    /// Optional archived filter (`Some(false)` = active only, `Some(true)` = archived only, `None` = all).
    pub archived: Option<bool>,
    /// Inclusive lower bound on `created_at` (Unix ms).
    pub since_ms: Option<i64>,
    /// Inclusive upper bound on `created_at` (Unix ms).
    pub until_ms: Option<i64>,
    /// Include `audio_opus` blobs in list results (defaults to `false` for speed).
    pub include_audio: bool,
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

/// Persisted custom dictionary word/phrase or snippet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictionaryEntry {
    pub phrase: String,
    pub replacement: String,
    pub is_snippet: bool,
    pub manually_added: bool,
    pub freq_used: i64,
    pub freq_seen: i64,
    pub last_used: Option<i64>,
    pub last_seen: Option<i64>,
}

impl DictionaryEntry {
    pub fn new(phrase: impl Into<String>, replacement: impl Into<String>) -> Self {
        Self {
            phrase: phrase.into(),
            replacement: replacement.into(),
            is_snippet: false,
            manually_added: true,
            freq_used: 0,
            freq_seen: 0,
            last_used: None,
            last_seen: None,
        }
    }

    pub fn snippet(trigger: impl Into<String>, expansion: impl Into<String>) -> Self {
        Self {
            phrase: trigger.into(),
            replacement: expansion.into(),
            is_snippet: true,
            manually_added: true,
            freq_used: 0,
            freq_seen: 0,
            last_used: None,
            last_seen: None,
        }
    }
}

/// Persisted scratchpad note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteRecord {
    pub id: String,
    pub title: String,
    pub content: String,
    pub created_at: i64,
    pub modified_at: i64,
    pub deleted: bool,
}

impl NoteRecord {
    pub fn new(title: impl Into<String>, content: impl Into<String>) -> Self {
        let now = now_ms();
        Self {
            id: Uuid::now_v7().to_string(),
            title: title.into(),
            content: content.into(),
            created_at: now,
            modified_at: now,
            deleted: false,
        }
    }
}

/// Persisted Polish mode invocation log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolishRecord {
    pub id: String,
    pub created_at: i64,
    pub app: String,
    pub instruction: String,
    pub initial_text: String,
    pub polished_text: String,
    pub status: String,
    pub processing_ms: i64,
    pub undone: bool,
}

impl PolishRecord {
    pub fn new(
        app: impl Into<String>,
        instruction: impl Into<String>,
        initial_text: impl Into<String>,
        polished_text: impl Into<String>,
        status: impl Into<String>,
        processing_ms: i64,
    ) -> Self {
        Self {
            id: Uuid::now_v7().to_string(),
            created_at: now_ms(),
            app: app.into(),
            instruction: instruction.into(),
            initial_text: initial_text.into(),
            polished_text: polished_text.into(),
            status: status.into(),
            processing_ms,
            undone: false,
        }
    }
}

/// Persisted meeting record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingRecord {
    pub id: String,
    pub title: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub audio_path: Option<String>,
    pub summary_md: Option<String>,
    pub language: Option<String>,
}

impl MeetingRecord {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            id: Uuid::now_v7().to_string(),
            title: title.into(),
            started_at: now_ms(),
            ended_at: None,
            audio_path: None,
            summary_md: None,
            language: None,
        }
    }
}

/// Known speaker profile with optional voiceprint embedding blob.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeakerRecord {
    pub id: i64,
    pub label: String,
    pub embedding: Option<Vec<u8>>,
}

/// Single diarized utterance belonging to a meeting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingSegment {
    pub id: i64,
    pub meeting_id: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub speaker_id: Option<i64>,
    pub text: String,
}

/// Daily aggregated usage statistics row (`stats_daily`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyStats {
    pub day: String,
    pub words: i64,
    pub dictations: i64,
    pub time_saved_s: i64,
}

/// Aggregated statistics summary over a date range.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatsSummary {
    pub from_day: String,
    pub to_day: String,
    pub total_words: i64,
    pub total_dictations: i64,
    pub total_time_saved_s: i64,
    pub total_duration_ms: i64,
    pub avg_wpm: f64,
    pub baseline_typing_wpm: f64,
}
