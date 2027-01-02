pub mod fts;
pub mod types;
mod worker;

use std::path::Path;
use std::thread;

use agam_core::{AgamError, Result, RetentionPolicy};
use tokio::sync::{mpsc, oneshot};

pub use fts::escape_fts5_query;
pub use types::{
    BASELINE_TYPING_WPM, DailyStats, DictionaryEntry, HistoryFilter, HistoryPage, HistoryRecord,
    MeetingRecord, MeetingSegment, NoteRecord, PolishRecord, SpeakerRecord, StatsSummary,
    count_words, day_string_from_ms, dt_to_ms, estimate_time_saved_s, ms_to_dt, now_ms,
};
use worker::{Command, StoreOpenTarget, run_worker};

const CHANNEL_CAPACITY: usize = 256;

/// Asynchronous SQLite store backed by a dedicated single-writer background thread.
///
/// `Store` is cheap to `Clone` and safe to share across async tasks (`Send + Sync`).
/// File-backed databases run in WAL mode with `foreign_keys = ON` and `busy_timeout = 5000`.
#[derive(Clone)]
pub struct Store {
    tx: mpsc::Sender<Command>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("closed", &self.tx.is_closed())
            .finish()
    }
}

impl Store {
    /// Open (or create) a WAL-mode SQLite database at `path` and run all pending migrations.
    pub async fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::spawn(StoreOpenTarget::File(path.as_ref().to_path_buf())).await
    }

    /// Open an isolated in-memory SQLite database and run all pending migrations.
    pub async fn open_in_memory() -> Result<Self> {
        Self::spawn(StoreOpenTarget::Memory).await
    }

    async fn spawn(target: StoreOpenTarget) -> Result<Self> {
        let (tx, rx) = mpsc::channel(CHANNEL_CAPACITY);
        let (init_tx, init_rx) = oneshot::channel();

        thread::Builder::new()
            .name("agam-store-writer".to_string())
            .spawn(move || run_worker(target, init_tx, rx))
            .map_err(|e| AgamError::Store(format!("failed to spawn store thread: {e}")))?;

        init_rx
            .await
            .map_err(|_| AgamError::Store("store worker exited before initialization".into()))??;

        Ok(Self { tx })
    }

    async fn call<T>(
        &self,
        make_cmd: impl FnOnce(oneshot::Sender<Result<T>>) -> Command,
    ) -> Result<T> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(make_cmd(reply_tx))
            .await
            .map_err(|_| AgamError::Store("store worker channel closed".into()))?;
        reply_rx
            .await
            .map_err(|_| AgamError::Store("store worker dropped reply channel".into()))?
    }

    /// Return the active SQLite `journal_mode` pragma (e.g. `"wal"` for file DBs, `"memory"` in-memory).
    pub async fn journal_mode(&self) -> Result<String> {
        self.call(|reply| Command::JournalMode { reply }).await
    }

    /// Return the applied SQLite schema `user_version`.
    pub async fn schema_version(&self) -> Result<u32> {
        self.call(|reply| Command::SchemaVersion { reply }).await
    }

    /// Return SQLite `EXPLAIN QUERY PLAN` details for core hot-path queries.
    pub async fn explain_query_plans(&self) -> Result<Vec<(String, String)>> {
        self.call(|reply| Command::ExplainQueryPlans { reply })
            .await
    }

    // -----------------------------------------------------------------------
    // History
    // -----------------------------------------------------------------------

    /// Insert a dictation history record and atomically update `stats_daily`.
    /// Returns the record ID (generating a UUIDv7 if `record.id` is empty).
    pub async fn insert_history(&self, record: HistoryRecord) -> Result<String> {
        self.call(|reply| Command::InsertHistory {
            record: Box::new(record),
            reply,
        })
        .await
    }

    /// Insert multiple history records in a single SQLite transaction.
    pub async fn insert_history_batch(&self, records: Vec<HistoryRecord>) -> Result<usize> {
        self.call(|reply| Command::InsertHistoryBatch { records, reply })
            .await
    }

    /// Update the user-edited text for an existing history row.
    pub async fn update_edited_text(
        &self,
        id: impl Into<String>,
        edited_text: Option<String>,
    ) -> Result<bool> {
        let id = id.into();
        self.call(|reply| Command::UpdateEditedText {
            id,
            edited_text,
            reply,
        })
        .await
    }

    /// Fetch a single history record by ID, optionally including its `audio_opus` blob.
    pub async fn get_history(
        &self,
        id: impl Into<String>,
        include_audio: bool,
    ) -> Result<Option<HistoryRecord>> {
        let id = id.into();
        self.call(|reply| Command::GetHistory {
            id,
            include_audio,
            reply,
        })
        .await
    }

    /// List or full-text search history records with pagination and filters.
    pub async fn list_history(&self, filter: HistoryFilter) -> Result<HistoryPage> {
        self.call(|reply| Command::ListHistory { filter, reply })
            .await
    }

    /// Archive or unarchive a history record.
    pub async fn set_history_archived(
        &self,
        id: impl Into<String>,
        archived: bool,
    ) -> Result<bool> {
        let id = id.into();
        self.call(|reply| Command::SetHistoryArchived {
            id,
            archived,
            reply,
        })
        .await
    }

    /// Permanently delete a history record (FTS5 index stays synced via trigger).
    pub async fn delete_history(&self, id: impl Into<String>) -> Result<bool> {
        let id = id.into();
        self.call(|reply| Command::DeleteHistory { id, reply })
            .await
    }

    /// Count history rows (optionally including archived records).
    pub async fn count_history(&self, include_archived: bool) -> Result<u64> {
        self.call(|reply| Command::CountHistory {
            include_archived,
            reply,
        })
        .await
    }

    /// Prune stored `audio_opus` blobs according to `policy`, returning the count of pruned rows.
    pub async fn prune_audio_blobs(&self, policy: RetentionPolicy) -> Result<u64> {
        self.prune_audio_blobs_at(policy, now_ms()).await
    }

    /// Same as [`prune_audio_blobs`](Self::prune_audio_blobs) using an explicit reference timestamp.
    pub async fn prune_audio_blobs_at(&self, policy: RetentionPolicy, at_ms: i64) -> Result<u64> {
        self.call(|reply| Command::PruneAudioBlobs {
            policy,
            now_ms: at_ms,
            reply,
        })
        .await
    }

    // -----------------------------------------------------------------------
    // Daily stats
    // -----------------------------------------------------------------------

    /// Query daily usage statistics for the inclusive UTC day range `[from_day, to_day]` (`YYYY-MM-DD`).
    pub async fn query_stats_range(
        &self,
        from_day: impl Into<String>,
        to_day: impl Into<String>,
    ) -> Result<Vec<DailyStats>> {
        let from_day = from_day.into();
        let to_day = to_day.into();
        self.call(|reply| Command::QueryStatsRange {
            from_day,
            to_day,
            reply,
        })
        .await
    }

    /// Return aggregated totals, average dictation WPM, and time saved for `[from_day, to_day]`.
    pub async fn stats_totals(
        &self,
        from_day: impl Into<String>,
        to_day: impl Into<String>,
    ) -> Result<StatsSummary> {
        let from_day = from_day.into();
        let to_day = to_day.into();
        self.call(|reply| Command::StatsTotals {
            from_day,
            to_day,
            reply,
        })
        .await
    }

    /// Return the active consecutive local-day dictation streak ending today (or yesterday).
    ///
    /// Uses indexed range checks on `idx_history_created_at` so cost scales with streak length.
    pub async fn stats_streak_days(&self) -> Result<u64> {
        self.call(|reply| Command::StatsStreakDays {
            now_ms: now_ms(),
            reply,
        })
        .await
    }

    // -----------------------------------------------------------------------
    // Dictionary & snippets
    // -----------------------------------------------------------------------

    pub async fn upsert_dictionary(&self, entry: DictionaryEntry) -> Result<()> {
        self.call(|reply| Command::UpsertDictionary { entry, reply })
            .await
    }

    pub async fn delete_dictionary(&self, phrase: impl Into<String>) -> Result<bool> {
        let phrase = phrase.into();
        self.call(|reply| Command::DeleteDictionary { phrase, reply })
            .await
    }

    pub async fn increment_dictionary_used(&self, phrase: impl Into<String>) -> Result<bool> {
        let phrase = phrase.into();
        self.call(|reply| Command::IncrementDictionaryUsed {
            phrase,
            at_ms: now_ms(),
            reply,
        })
        .await
    }

    pub async fn increment_dictionary_seen(&self, phrase: impl Into<String>) -> Result<bool> {
        let phrase = phrase.into();
        self.call(|reply| Command::IncrementDictionarySeen {
            phrase,
            at_ms: now_ms(),
            reply,
        })
        .await
    }

    pub async fn list_dictionary(&self, snippets_only: bool) -> Result<Vec<DictionaryEntry>> {
        self.call(|reply| Command::ListDictionary {
            snippets_only,
            reply,
        })
        .await
    }

    pub async fn top_hotwords(&self, limit: usize) -> Result<Vec<DictionaryEntry>> {
        self.call(|reply| Command::TopHotwords { limit, reply })
            .await
    }

    // -----------------------------------------------------------------------
    // Notes
    // -----------------------------------------------------------------------

    pub async fn create_note(&self, note: NoteRecord) -> Result<String> {
        self.call(|reply| Command::CreateNote { note, reply }).await
    }

    pub async fn update_note(
        &self,
        id: impl Into<String>,
        title: impl Into<String>,
        content: impl Into<String>,
    ) -> Result<bool> {
        let id = id.into();
        let title = title.into();
        let content = content.into();
        self.call(|reply| Command::UpdateNote {
            id,
            title,
            content,
            modified_at: now_ms(),
            reply,
        })
        .await
    }

    pub async fn soft_delete_note(&self, id: impl Into<String>) -> Result<bool> {
        let id = id.into();
        self.call(|reply| Command::SoftDeleteNote {
            id,
            modified_at: now_ms(),
            reply,
        })
        .await
    }

    pub async fn list_notes(&self, include_deleted: bool, limit: u64) -> Result<Vec<NoteRecord>> {
        self.call(|reply| Command::ListNotes {
            include_deleted,
            limit,
            reply,
        })
        .await
    }

    pub async fn get_note(&self, id: impl Into<String>) -> Result<Option<NoteRecord>> {
        let id = id.into();
        self.call(|reply| Command::GetNote { id, reply }).await
    }

    /// Count active (non-deleted) notes.
    pub async fn count_notes(&self) -> Result<u64> {
        self.call(|reply| Command::CountNotes { reply }).await
    }

    // -----------------------------------------------------------------------
    // Polish
    // -----------------------------------------------------------------------

    pub async fn insert_polish(&self, record: PolishRecord) -> Result<String> {
        self.call(|reply| Command::InsertPolish { record, reply })
            .await
    }

    pub async fn mark_polish_undone(&self, id: impl Into<String>, undone: bool) -> Result<bool> {
        let id = id.into();
        self.call(|reply| Command::MarkPolishUndone { id, undone, reply })
            .await
    }

    pub async fn list_recent_polish(&self, limit: u64) -> Result<Vec<PolishRecord>> {
        self.call(|reply| Command::ListRecentPolish { limit, reply })
            .await
    }

    // -----------------------------------------------------------------------
    // Meetings & speakers
    // -----------------------------------------------------------------------

    pub async fn create_meeting(&self, meeting: MeetingRecord) -> Result<String> {
        self.call(|reply| Command::CreateMeeting { meeting, reply })
            .await
    }

    pub async fn finish_meeting(
        &self,
        id: impl Into<String>,
        ended_at: i64,
        audio_path: Option<String>,
    ) -> Result<bool> {
        let id = id.into();
        self.call(|reply| Command::FinishMeeting {
            id,
            ended_at,
            audio_path,
            reply,
        })
        .await
    }

    pub async fn update_meeting_summary(
        &self,
        id: impl Into<String>,
        summary_md: impl Into<String>,
    ) -> Result<bool> {
        let id = id.into();
        let summary_md = summary_md.into();
        self.call(|reply| Command::UpdateMeetingSummary {
            id,
            summary_md,
            reply,
        })
        .await
    }

    pub async fn get_meeting(&self, id: impl Into<String>) -> Result<Option<MeetingRecord>> {
        let id = id.into();
        self.call(|reply| Command::GetMeeting { id, reply }).await
    }

    pub async fn list_meetings(&self, limit: u64) -> Result<Vec<MeetingRecord>> {
        self.call(|reply| Command::ListMeetings { limit, reply })
            .await
    }

    pub async fn delete_meeting(&self, id: impl Into<String>) -> Result<bool> {
        let id = id.into();
        self.call(|reply| Command::DeleteMeeting { id, reply })
            .await
    }

    pub async fn add_meeting_segment(&self, segment: MeetingSegment) -> Result<i64> {
        self.call(|reply| Command::AddMeetingSegment { segment, reply })
            .await
    }

    pub async fn list_meeting_segments(
        &self,
        meeting_id: impl Into<String>,
    ) -> Result<Vec<MeetingSegment>> {
        let meeting_id = meeting_id.into();
        self.call(|reply| Command::ListMeetingSegments { meeting_id, reply })
            .await
    }

    pub async fn create_speaker(
        &self,
        label: impl Into<String>,
        embedding: Option<Vec<u8>>,
    ) -> Result<i64> {
        let label = label.into();
        self.call(|reply| Command::CreateSpeaker {
            label,
            embedding,
            reply,
        })
        .await
    }

    pub async fn rename_speaker(&self, id: i64, label: impl Into<String>) -> Result<bool> {
        let label = label.into();
        self.call(|reply| Command::RenameSpeaker { id, label, reply })
            .await
    }

    pub async fn update_speaker_embedding(
        &self,
        id: i64,
        embedding: Option<Vec<u8>>,
    ) -> Result<bool> {
        self.call(|reply| Command::UpdateSpeakerEmbedding {
            id,
            embedding,
            reply,
        })
        .await
    }

    pub async fn list_speakers(&self) -> Result<Vec<SpeakerRecord>> {
        self.call(|reply| Command::ListSpeakers { reply }).await
    }
}
