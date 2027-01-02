use std::path::Path;

use agam_core::{AgamError, Result, RetentionPolicy};
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter, types::Value};
use rusqlite_migration::{M, Migrations};
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, warn};
use uuid::Uuid;

use crate::fts::escape_fts5_query;
use crate::types::{
    BASELINE_TYPING_WPM, DailyStats, DictionaryEntry, HistoryFilter, HistoryPage, HistoryRecord,
    MeetingRecord, MeetingSegment, NoteRecord, PolishRecord, SpeakerRecord, StatsSummary,
    count_words, day_string_from_ms, estimate_time_saved_s, now_ms,
};

const MIGRATION_V1: &str = include_str!("../migrations/V1__init.sql");
const MIGRATION_V2: &str = include_str!("../migrations/V2__perf_indexes.sql");

fn db_err(e: impl std::fmt::Display) -> AgamError {
    AgamError::Store(e.to_string())
}

pub(crate) enum StoreOpenTarget {
    File(std::path::PathBuf),
    Memory,
}

pub(crate) enum Command {
    JournalMode {
        reply: oneshot::Sender<Result<String>>,
    },
    SchemaVersion {
        reply: oneshot::Sender<Result<u32>>,
    },
    ExplainQueryPlans {
        reply: oneshot::Sender<Result<Vec<(String, String)>>>,
    },
    InsertHistory {
        record: Box<HistoryRecord>,
        reply: oneshot::Sender<Result<String>>,
    },
    InsertHistoryBatch {
        records: Vec<HistoryRecord>,
        reply: oneshot::Sender<Result<usize>>,
    },
    UpdateEditedText {
        id: String,
        edited_text: Option<String>,
        reply: oneshot::Sender<Result<bool>>,
    },
    GetHistory {
        id: String,
        include_audio: bool,
        reply: oneshot::Sender<Result<Option<HistoryRecord>>>,
    },
    ListHistory {
        filter: HistoryFilter,
        reply: oneshot::Sender<Result<HistoryPage>>,
    },
    SetHistoryArchived {
        id: String,
        archived: bool,
        reply: oneshot::Sender<Result<bool>>,
    },
    DeleteHistory {
        id: String,
        reply: oneshot::Sender<Result<bool>>,
    },
    CountHistory {
        include_archived: bool,
        reply: oneshot::Sender<Result<u64>>,
    },
    PruneAudioBlobs {
        policy: RetentionPolicy,
        now_ms: i64,
        reply: oneshot::Sender<Result<u64>>,
    },
    QueryStatsRange {
        from_day: String,
        to_day: String,
        reply: oneshot::Sender<Result<Vec<DailyStats>>>,
    },
    StatsTotals {
        from_day: String,
        to_day: String,
        reply: oneshot::Sender<Result<StatsSummary>>,
    },
    StatsStreakDays {
        now_ms: i64,
        reply: oneshot::Sender<Result<u64>>,
    },
    UpsertDictionary {
        entry: DictionaryEntry,
        reply: oneshot::Sender<Result<()>>,
    },
    DeleteDictionary {
        phrase: String,
        reply: oneshot::Sender<Result<bool>>,
    },
    IncrementDictionaryUsed {
        phrase: String,
        at_ms: i64,
        reply: oneshot::Sender<Result<bool>>,
    },
    IncrementDictionarySeen {
        phrase: String,
        at_ms: i64,
        reply: oneshot::Sender<Result<bool>>,
    },
    ListDictionary {
        snippets_only: bool,
        reply: oneshot::Sender<Result<Vec<DictionaryEntry>>>,
    },
    TopHotwords {
        limit: usize,
        reply: oneshot::Sender<Result<Vec<DictionaryEntry>>>,
    },
    CreateNote {
        note: NoteRecord,
        reply: oneshot::Sender<Result<String>>,
    },
    UpdateNote {
        id: String,
        title: String,
        content: String,
        modified_at: i64,
        reply: oneshot::Sender<Result<bool>>,
    },
    SoftDeleteNote {
        id: String,
        modified_at: i64,
        reply: oneshot::Sender<Result<bool>>,
    },
    ListNotes {
        include_deleted: bool,
        limit: u64,
        reply: oneshot::Sender<Result<Vec<NoteRecord>>>,
    },
    GetNote {
        id: String,
        reply: oneshot::Sender<Result<Option<NoteRecord>>>,
    },
    CountNotes {
        reply: oneshot::Sender<Result<u64>>,
    },
    InsertPolish {
        record: PolishRecord,
        reply: oneshot::Sender<Result<String>>,
    },
    MarkPolishUndone {
        id: String,
        undone: bool,
        reply: oneshot::Sender<Result<bool>>,
    },
    ListRecentPolish {
        limit: u64,
        reply: oneshot::Sender<Result<Vec<PolishRecord>>>,
    },
    CreateMeeting {
        meeting: MeetingRecord,
        reply: oneshot::Sender<Result<String>>,
    },
    FinishMeeting {
        id: String,
        ended_at: i64,
        audio_path: Option<String>,
        reply: oneshot::Sender<Result<bool>>,
    },
    UpdateMeetingSummary {
        id: String,
        summary_md: String,
        reply: oneshot::Sender<Result<bool>>,
    },
    GetMeeting {
        id: String,
        reply: oneshot::Sender<Result<Option<MeetingRecord>>>,
    },
    ListMeetings {
        limit: u64,
        reply: oneshot::Sender<Result<Vec<MeetingRecord>>>,
    },
    DeleteMeeting {
        id: String,
        reply: oneshot::Sender<Result<bool>>,
    },
    AddMeetingSegment {
        segment: MeetingSegment,
        reply: oneshot::Sender<Result<i64>>,
    },
    ListMeetingSegments {
        meeting_id: String,
        reply: oneshot::Sender<Result<Vec<MeetingSegment>>>,
    },
    CreateSpeaker {
        label: String,
        embedding: Option<Vec<u8>>,
        reply: oneshot::Sender<Result<i64>>,
    },
    RenameSpeaker {
        id: i64,
        label: String,
        reply: oneshot::Sender<Result<bool>>,
    },
    UpdateSpeakerEmbedding {
        id: i64,
        embedding: Option<Vec<u8>>,
        reply: oneshot::Sender<Result<bool>>,
    },
    ListSpeakers {
        reply: oneshot::Sender<Result<Vec<SpeakerRecord>>>,
    },
}

fn open_and_migrate(target: &StoreOpenTarget) -> Result<Connection> {
    let mut conn = match target {
        StoreOpenTarget::File(path) => {
            ensure_parent_dir(path)?;
            Connection::open(path).map_err(db_err)?
        }
        StoreOpenTarget::Memory => Connection::open_in_memory().map_err(db_err)?,
    };

    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )
    .map_err(db_err)?;

    if matches!(target, StoreOpenTarget::File(_)) {
        let mode: String = conn
            .pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))
            .map_err(db_err)?;
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(db_err)?;
        debug!(journal_mode = %mode, "configured SQLite file connection");
    }

    let migrations = Migrations::new(vec![M::up(MIGRATION_V1), M::up(MIGRATION_V2)]);
    migrations.to_latest(&mut conn).map_err(db_err)?;

    Ok(conn)
}

fn ensure_parent_dir(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}

pub(crate) fn run_worker(
    target: StoreOpenTarget,
    init_tx: oneshot::Sender<Result<()>>,
    mut rx: mpsc::Receiver<Command>,
) {
    let mut conn = match open_and_migrate(&target) {
        Ok(c) => {
            let _ = init_tx.send(Ok(()));
            c
        }
        Err(e) => {
            let _ = init_tx.send(Err(e));
            return;
        }
    };

    while let Some(cmd) = rx.blocking_recv() {
        match cmd {
            Command::JournalMode { reply } => {
                let res = conn
                    .query_row("PRAGMA journal_mode;", [], |r| r.get::<_, String>(0))
                    .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::SchemaVersion { reply } => {
                let res = conn
                    .query_row("PRAGMA user_version;", [], |r| r.get::<_, u32>(0))
                    .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::ExplainQueryPlans { reply } => {
                let _ = reply.send(explain_query_plans(&conn));
            }
            Command::InsertHistory { record, reply } => {
                let _ = reply.send(insert_history_tx(&mut conn, *record));
            }
            Command::InsertHistoryBatch { records, reply } => {
                let _ = reply.send(insert_history_batch_tx(&mut conn, records));
            }
            Command::UpdateEditedText {
                id,
                edited_text,
                reply,
            } => {
                let res = conn
                    .execute(
                        "UPDATE history SET edited_text = ?1 WHERE id = ?2",
                        params![edited_text, id],
                    )
                    .map(|n| n > 0)
                    .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::GetHistory {
                id,
                include_audio,
                reply,
            } => {
                let _ = reply.send(get_history(&conn, &id, include_audio));
            }
            Command::ListHistory { filter, reply } => {
                let _ = reply.send(list_history(&conn, &filter));
            }
            Command::SetHistoryArchived {
                id,
                archived,
                reply,
            } => {
                let res = conn
                    .execute(
                        "UPDATE history SET archived = ?1 WHERE id = ?2",
                        params![i32::from(archived), id],
                    )
                    .map(|n| n > 0)
                    .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::DeleteHistory { id, reply } => {
                let res = conn
                    .execute("DELETE FROM history WHERE id = ?1", params![id])
                    .map(|n| n > 0)
                    .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::CountHistory {
                include_archived,
                reply,
            } => {
                let res = if include_archived {
                    conn.query_row("SELECT COUNT(*) FROM history", [], |r| {
                        Ok(r.get::<_, i64>(0)?.max(0) as u64)
                    })
                } else {
                    conn.query_row("SELECT COUNT(*) FROM history WHERE archived = 0", [], |r| {
                        Ok(r.get::<_, i64>(0)?.max(0) as u64)
                    })
                }
                .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::PruneAudioBlobs {
                policy,
                now_ms,
                reply,
            } => {
                let _ = reply.send(prune_audio_blobs(&conn, policy, now_ms));
            }
            Command::QueryStatsRange {
                from_day,
                to_day,
                reply,
            } => {
                let _ = reply.send(query_stats_range(&conn, &from_day, &to_day));
            }
            Command::StatsTotals {
                from_day,
                to_day,
                reply,
            } => {
                let _ = reply.send(stats_totals(&conn, &from_day, &to_day));
            }
            Command::StatsStreakDays { now_ms, reply } => {
                let _ = reply.send(stats_streak_days_at(&conn, now_ms));
            }
            Command::UpsertDictionary { entry, reply } => {
                let _ = reply.send(upsert_dictionary(&conn, &entry));
            }
            Command::DeleteDictionary { phrase, reply } => {
                let res = conn
                    .execute("DELETE FROM dictionary WHERE phrase = ?1", params![phrase])
                    .map(|n| n > 0)
                    .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::IncrementDictionaryUsed {
                phrase,
                at_ms,
                reply,
            } => {
                let res = conn
                    .execute(
                        "UPDATE dictionary
                         SET freq_used = freq_used + 1, last_used = ?1
                         WHERE phrase = ?2",
                        params![at_ms, phrase],
                    )
                    .map(|n| n > 0)
                    .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::IncrementDictionarySeen {
                phrase,
                at_ms,
                reply,
            } => {
                let res = conn
                    .execute(
                        "UPDATE dictionary
                         SET freq_seen = freq_seen + 1, last_seen = ?1
                         WHERE phrase = ?2",
                        params![at_ms, phrase],
                    )
                    .map(|n| n > 0)
                    .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::ListDictionary {
                snippets_only,
                reply,
            } => {
                let _ = reply.send(list_dictionary(&conn, snippets_only));
            }
            Command::TopHotwords { limit, reply } => {
                let _ = reply.send(top_hotwords(&conn, limit));
            }
            Command::CreateNote { note, reply } => {
                let _ = reply.send(create_note(&conn, note));
            }
            Command::UpdateNote {
                id,
                title,
                content,
                modified_at,
                reply,
            } => {
                let res = conn
                    .execute(
                        "UPDATE notes
                         SET title = ?1, content = ?2, modified_at = ?3
                         WHERE id = ?4 AND deleted = 0",
                        params![title, content, modified_at, id],
                    )
                    .map(|n| n > 0)
                    .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::SoftDeleteNote {
                id,
                modified_at,
                reply,
            } => {
                let res = conn
                    .execute(
                        "UPDATE notes SET deleted = 1, modified_at = ?1 WHERE id = ?2",
                        params![modified_at, id],
                    )
                    .map(|n| n > 0)
                    .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::ListNotes {
                include_deleted,
                limit,
                reply,
            } => {
                let _ = reply.send(list_notes(&conn, include_deleted, limit));
            }
            Command::GetNote { id, reply } => {
                let _ = reply.send(get_note(&conn, &id));
            }
            Command::CountNotes { reply } => {
                let _ = reply.send(count_notes(&conn));
            }
            Command::InsertPolish { record, reply } => {
                let _ = reply.send(insert_polish(&conn, record));
            }
            Command::MarkPolishUndone { id, undone, reply } => {
                let res = conn
                    .execute(
                        "UPDATE polish SET undone = ?1 WHERE id = ?2",
                        params![i32::from(undone), id],
                    )
                    .map(|n| n > 0)
                    .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::ListRecentPolish { limit, reply } => {
                let _ = reply.send(list_recent_polish(&conn, limit));
            }
            Command::CreateMeeting { meeting, reply } => {
                let _ = reply.send(create_meeting(&conn, meeting));
            }
            Command::FinishMeeting {
                id,
                ended_at,
                audio_path,
                reply,
            } => {
                let res = conn
                    .execute(
                        "UPDATE meetings
                         SET ended_at = ?1, audio_path = COALESCE(?2, audio_path)
                         WHERE id = ?3",
                        params![ended_at, audio_path, id],
                    )
                    .map(|n| n > 0)
                    .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::UpdateMeetingSummary {
                id,
                summary_md,
                reply,
            } => {
                let res = conn
                    .execute(
                        "UPDATE meetings SET summary_md = ?1 WHERE id = ?2",
                        params![summary_md, id],
                    )
                    .map(|n| n > 0)
                    .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::GetMeeting { id, reply } => {
                let _ = reply.send(get_meeting(&conn, &id));
            }
            Command::ListMeetings { limit, reply } => {
                let _ = reply.send(list_meetings(&conn, limit));
            }
            Command::DeleteMeeting { id, reply } => {
                let _ = reply.send(delete_meeting(&conn, &id));
            }
            Command::AddMeetingSegment { segment, reply } => {
                let _ = reply.send(add_meeting_segment(&conn, &segment));
            }
            Command::ListMeetingSegments { meeting_id, reply } => {
                let _ = reply.send(list_meeting_segments(&conn, &meeting_id));
            }
            Command::CreateSpeaker {
                label,
                embedding,
                reply,
            } => {
                let res = conn
                    .execute(
                        "INSERT INTO speakers (label, embedding) VALUES (?1, ?2)",
                        params![label, embedding],
                    )
                    .map(|_| conn.last_insert_rowid())
                    .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::RenameSpeaker { id, label, reply } => {
                let res = conn
                    .execute(
                        "UPDATE speakers SET label = ?1 WHERE id = ?2",
                        params![label, id],
                    )
                    .map(|n| n > 0)
                    .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::UpdateSpeakerEmbedding {
                id,
                embedding,
                reply,
            } => {
                let res = conn
                    .execute(
                        "UPDATE speakers SET embedding = ?1 WHERE id = ?2",
                        params![embedding, id],
                    )
                    .map(|n| n > 0)
                    .map_err(db_err);
                let _ = reply.send(res);
            }
            Command::ListSpeakers { reply } => {
                let _ = reply.send(list_speakers(&conn));
            }
        }
    }

    if let Err(e) = conn.close() {
        warn!(error = %e.1, "failed to close SQLite connection cleanly");
    }
}

fn insert_history_inner(
    tx: &rusqlite::Transaction<'_>,
    mut record: HistoryRecord,
) -> Result<String> {
    if record.id.trim().is_empty() {
        record.id = Uuid::now_v7().to_string();
    }
    if record.created_at == 0 {
        record.created_at = now_ms();
    }
    if record.words <= 0 && !record.final_text.trim().is_empty() {
        record.words = count_words(&record.final_text);
    }

    tx.execute(
        "INSERT INTO history (
            id, created_at, app, window_title, url, language,
            asr_engine, llm_engine, asr_text, cleaned_text, final_text, edited_text,
            status, duration_ms, speech_ms, words,
            lat_asr_ms, lat_llm_ms, lat_total_ms, audio_opus, archived
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6,
            ?7, ?8, ?9, ?10, ?11, ?12,
            ?13, ?14, ?15, ?16,
            ?17, ?18, ?19, ?20, ?21
        )",
        params![
            record.id,
            record.created_at,
            record.app,
            record.window_title,
            record.url,
            record.language,
            record.asr_engine,
            record.llm_engine,
            record.asr_text,
            record.cleaned_text,
            record.final_text,
            record.edited_text,
            record.status,
            record.duration_ms,
            record.speech_ms,
            record.words,
            record.lat_asr_ms,
            record.lat_llm_ms,
            record.lat_total_ms,
            record.audio_opus,
            i32::from(record.archived),
        ],
    )
    .map_err(db_err)?;

    let day = day_string_from_ms(record.created_at);
    let saved_s = estimate_time_saved_s(record.words, record.duration_ms, record.speech_ms);
    tx.execute(
        "INSERT INTO stats_daily (day, words, dictations, time_saved_s)
         VALUES (?1, ?2, 1, ?3)
         ON CONFLICT(day) DO UPDATE SET
             words = words + excluded.words,
             dictations = dictations + 1,
             time_saved_s = time_saved_s + excluded.time_saved_s",
        params![day, record.words, saved_s],
    )
    .map_err(db_err)?;

    Ok(record.id)
}

fn insert_history_tx(conn: &mut Connection, record: HistoryRecord) -> Result<String> {
    let tx = conn.transaction().map_err(db_err)?;
    let id = insert_history_inner(&tx, record)?;
    tx.commit().map_err(db_err)?;
    Ok(id)
}

fn insert_history_batch_tx(conn: &mut Connection, records: Vec<HistoryRecord>) -> Result<usize> {
    let count = records.len();
    let tx = conn.transaction().map_err(db_err)?;
    for rec in records {
        insert_history_inner(&tx, rec)?;
    }
    tx.commit().map_err(db_err)?;
    Ok(count)
}

fn row_to_history(row: &Row<'_>, include_audio: bool) -> rusqlite::Result<HistoryRecord> {
    let audio_opus = if include_audio {
        row.get::<_, Option<Vec<u8>>>(19)?
    } else {
        None
    };
    let archived_int: i32 = row.get(20)?;
    Ok(HistoryRecord {
        id: row.get(0)?,
        created_at: row.get(1)?,
        app: row.get(2)?,
        window_title: row.get(3)?,
        url: row.get(4)?,
        language: row.get(5)?,
        asr_engine: row.get(6)?,
        llm_engine: row.get(7)?,
        asr_text: row.get(8)?,
        cleaned_text: row.get(9)?,
        final_text: row.get(10)?,
        edited_text: row.get(11)?,
        status: row.get(12)?,
        duration_ms: row.get(13)?,
        speech_ms: row.get(14)?,
        words: row.get(15)?,
        lat_asr_ms: row.get(16)?,
        lat_llm_ms: row.get(17)?,
        lat_total_ms: row.get(18)?,
        audio_opus,
        archived: archived_int != 0,
    })
}

fn history_select_cols(include_audio: bool) -> &'static str {
    if include_audio {
        "h.id, h.created_at, h.app, h.window_title, h.url, h.language,
         h.asr_engine, h.llm_engine, h.asr_text, h.cleaned_text, h.final_text, h.edited_text,
         h.status, h.duration_ms, h.speech_ms, h.words,
         h.lat_asr_ms, h.lat_llm_ms, h.lat_total_ms, h.audio_opus, h.archived"
    } else {
        "h.id, h.created_at, h.app, h.window_title, h.url, h.language,
         h.asr_engine, h.llm_engine, h.asr_text, h.cleaned_text, h.final_text, h.edited_text,
         h.status, h.duration_ms, h.speech_ms, h.words,
         h.lat_asr_ms, h.lat_llm_ms, h.lat_total_ms, NULL, h.archived"
    }
}

fn get_history(conn: &Connection, id: &str, include_audio: bool) -> Result<Option<HistoryRecord>> {
    let sql = format!(
        "SELECT {} FROM history h WHERE h.id = ?1",
        history_select_cols(include_audio)
    );
    conn.query_row(&sql, params![id], |r| row_to_history(r, include_audio))
        .optional()
        .map_err(db_err)
}

fn list_history(conn: &Connection, filter: &HistoryFilter) -> Result<HistoryPage> {
    let limit = if filter.limit == 0 {
        50
    } else {
        filter.limit.min(500)
    };

    let fts_match = match filter.query.as_deref() {
        Some(q) if !q.trim().is_empty() => match escape_fts5_query(q) {
            Some(escaped) => Some(escaped),
            None => {
                return Ok(HistoryPage {
                    items: Vec::new(),
                    total: 0,
                    offset: filter.offset,
                    limit,
                });
            }
        },
        _ => None,
    };

    let mut from_clause = String::from("FROM history h");
    let mut conditions: Vec<String> = Vec::new();
    let mut bind_values: Vec<Value> = Vec::new();

    if let Some(ref fts_q) = fts_match {
        from_clause.push_str(" JOIN history_fts ON history_fts.rowid = h.rowid");
        conditions.push("history_fts MATCH ?".to_string());
        bind_values.push(Value::Text(fts_q.clone()));
    }
    if let Some(ref app) = filter.app {
        conditions.push("h.app = ?".to_string());
        bind_values.push(Value::Text(app.clone()));
    }
    if let Some(archived) = filter.archived {
        conditions.push("h.archived = ?".to_string());
        bind_values.push(Value::Integer(i64::from(archived)));
    }
    if let Some(since_ms) = filter.since_ms {
        conditions.push("h.created_at >= ?".to_string());
        bind_values.push(Value::Integer(since_ms));
    }
    if let Some(until_ms) = filter.until_ms {
        conditions.push("h.created_at <= ?".to_string());
        bind_values.push(Value::Integer(until_ms));
    }

    let where_clause = if conditions.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", conditions.join(" AND "))
    };

    let count_sql = format!("SELECT COUNT(*) {from_clause}{where_clause}");
    let total: u64 = conn
        .query_row(&count_sql, params_from_iter(bind_values.iter()), |r| {
            Ok(r.get::<_, i64>(0)?.max(0) as u64)
        })
        .map_err(db_err)?;

    let mut page_values = bind_values;
    page_values.push(Value::Integer(limit as i64));
    page_values.push(Value::Integer(filter.offset as i64));

    let order_by = if fts_match.is_some() {
        "ORDER BY bm25(history_fts), h.created_at DESC"
    } else {
        "ORDER BY h.created_at DESC"
    };

    let data_sql = format!(
        "SELECT {} {from_clause}{where_clause} {order_by} LIMIT ? OFFSET ?",
        history_select_cols(filter.include_audio)
    );
    let mut stmt = conn.prepare(&data_sql).map_err(db_err)?;
    let rows = stmt
        .query_map(params_from_iter(page_values.iter()), |r| {
            row_to_history(r, filter.include_audio)
        })
        .map_err(db_err)?;

    let mut items = Vec::new();
    for row in rows {
        items.push(row.map_err(db_err)?);
    }

    Ok(HistoryPage {
        items,
        total,
        offset: filter.offset,
        limit,
    })
}

fn prune_audio_blobs(conn: &Connection, policy: RetentionPolicy, now_ms: i64) -> Result<u64> {
    match policy {
        RetentionPolicy::Forever => Ok(0),
        RetentionPolicy::Never => conn
            .execute(
                "UPDATE history SET audio_opus = NULL WHERE audio_opus IS NOT NULL",
                [],
            )
            .map(|n| n as u64)
            .map_err(db_err),
        RetentionPolicy::Days(days) => {
            let cutoff_ms = now_ms.saturating_sub(i64::from(days) * 86_400_000);
            conn.execute(
                "UPDATE history
                 SET audio_opus = NULL
                 WHERE audio_opus IS NOT NULL AND created_at < ?1",
                params![cutoff_ms],
            )
            .map(|n| n as u64)
            .map_err(db_err)
        }
    }
}

fn query_stats_range(conn: &Connection, from_day: &str, to_day: &str) -> Result<Vec<DailyStats>> {
    let mut stmt = conn
        .prepare(
            "SELECT day, words, dictations, time_saved_s
             FROM stats_daily
             WHERE day >= ?1 AND day <= ?2
             ORDER BY day ASC",
        )
        .map_err(db_err)?;
    let rows = stmt
        .query_map(params![from_day, to_day], |r| {
            Ok(DailyStats {
                day: r.get(0)?,
                words: r.get(1)?,
                dictations: r.get(2)?,
                time_saved_s: r.get(3)?,
            })
        })
        .map_err(db_err)?;

    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(db_err)?);
    }
    Ok(out)
}

fn parse_local_day_start_ms(day: &str) -> Option<i64> {
    let date = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    local_day_start_ms(date)
}

fn parse_local_day_end_exclusive_ms(day: &str) -> Option<i64> {
    let date = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .ok()?
        .succ_opt()?;
    local_day_start_ms(date)
}

fn explain_query_plans(conn: &Connection) -> Result<Vec<(String, String)>> {
    let queries = [
        (
            "list_history_home",
            "EXPLAIN QUERY PLAN SELECT id FROM history WHERE archived = 0 ORDER BY created_at DESC LIMIT 200",
        ),
        (
            "stats_totals_range",
            "EXPLAIN QUERY PLAN SELECT COALESCE(SUM(words), 0) FROM history WHERE created_at >= 1700000000000 AND created_at < 1700086400000",
        ),
        (
            "prune_audio_blobs",
            "EXPLAIN QUERY PLAN UPDATE history SET audio_opus = NULL WHERE audio_opus IS NOT NULL AND created_at < 1700000000000",
        ),
        (
            "list_history_fts",
            "EXPLAIN QUERY PLAN SELECT h.id FROM history h JOIN history_fts ON history_fts.rowid = h.rowid WHERE history_fts MATCH '\"test\"' ORDER BY bm25(history_fts), h.created_at DESC LIMIT 25",
        ),
    ];

    let mut out = Vec::with_capacity(queries.len());
    for (name, sql) in queries {
        let mut stmt = conn.prepare(sql).map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(3))
            .map_err(db_err)?;
        let mut details = Vec::new();
        for row in rows {
            details.push(row.map_err(db_err)?);
        }
        out.push((name.to_string(), details.join(" | ")));
    }
    Ok(out)
}

fn stats_totals(conn: &Connection, from_day: &str, to_day: &str) -> Result<StatsSummary> {
    let (total_words, total_dictations, total_time_saved_s): (i64, i64, i64) = conn
        .query_row(
            "SELECT COALESCE(SUM(words), 0),
                    COALESCE(SUM(dictations), 0),
                    COALESCE(SUM(time_saved_s), 0)
             FROM stats_daily
             WHERE day >= ?1 AND day <= ?2",
            params![from_day, to_day],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(db_err)?;

    // Use integer local-day epoch millisecond bounds so SQLite executes an index range scan
    // on `idx_history_created_at` and agrees with `day_string_from_ms` and `stats_streak_days`.
    let (hist_words, total_duration_ms): (i64, i64) = match (
        parse_local_day_start_ms(from_day),
        parse_local_day_end_exclusive_ms(to_day),
    ) {
        (Some(start_ms), Some(end_ms)) => conn
            .query_row(
                "SELECT COALESCE(SUM(words), 0),
                        COALESCE(SUM(CASE WHEN duration_ms > 0 THEN duration_ms ELSE speech_ms END), 0)
                 FROM history
                 WHERE created_at >= ?1 AND created_at < ?2",
                params![start_ms, end_ms],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(db_err)?,
        _ => (0, 0),
    };

    let avg_wpm = if total_duration_ms > 0 {
        (hist_words as f64) / ((total_duration_ms as f64) / 60_000.0)
    } else {
        0.0
    };

    Ok(StatsSummary {
        from_day: from_day.to_string(),
        to_day: to_day.to_string(),
        total_words,
        total_dictations,
        total_time_saved_s,
        total_duration_ms,
        avg_wpm,
        baseline_typing_wpm: BASELINE_TYPING_WPM,
    })
}

fn upsert_dictionary(conn: &Connection, entry: &DictionaryEntry) -> Result<()> {
    conn.execute(
        "INSERT INTO dictionary (
            phrase, replacement, is_snippet, manually_added,
            freq_used, freq_seen, last_used, last_seen
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
        ON CONFLICT(phrase) DO UPDATE SET
            replacement = excluded.replacement,
            is_snippet = excluded.is_snippet,
            manually_added = excluded.manually_added,
            freq_used = excluded.freq_used,
            freq_seen = excluded.freq_seen,
            last_used = excluded.last_used,
            last_seen = excluded.last_seen",
        params![
            entry.phrase,
            entry.replacement,
            i32::from(entry.is_snippet),
            i32::from(entry.manually_added),
            entry.freq_used,
            entry.freq_seen,
            entry.last_used,
            entry.last_seen,
        ],
    )
    .map_err(db_err)?;
    Ok(())
}

fn row_to_dict(row: &Row<'_>) -> rusqlite::Result<DictionaryEntry> {
    Ok(DictionaryEntry {
        phrase: row.get(0)?,
        replacement: row.get(1)?,
        is_snippet: row.get::<_, i32>(2)? != 0,
        manually_added: row.get::<_, i32>(3)? != 0,
        freq_used: row.get(4)?,
        freq_seen: row.get(5)?,
        last_used: row.get(6)?,
        last_seen: row.get(7)?,
    })
}

fn list_dictionary(conn: &Connection, snippets_only: bool) -> Result<Vec<DictionaryEntry>> {
    let sql = if snippets_only {
        "SELECT phrase, replacement, is_snippet, manually_added,
                freq_used, freq_seen, last_used, last_seen
         FROM dictionary
         WHERE is_snippet = 1
         ORDER BY phrase ASC"
    } else {
        "SELECT phrase, replacement, is_snippet, manually_added,
                freq_used, freq_seen, last_used, last_seen
         FROM dictionary
         ORDER BY phrase ASC"
    };
    let mut stmt = conn.prepare(sql).map_err(db_err)?;
    let rows = stmt.query_map([], row_to_dict).map_err(db_err)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(db_err)?);
    }
    Ok(out)
}

fn top_hotwords(conn: &Connection, limit: usize) -> Result<Vec<DictionaryEntry>> {
    let limit_i64 = limit.clamp(1, 500) as i64;
    let mut stmt = conn
        .prepare(
            "SELECT phrase, replacement, is_snippet, manually_added,
                    freq_used, freq_seen, last_used, last_seen
             FROM dictionary
             WHERE is_snippet = 0
             ORDER BY manually_added DESC, freq_used DESC, freq_seen DESC, phrase ASC
             LIMIT ?1",
        )
        .map_err(db_err)?;
    let rows = stmt
        .query_map(params![limit_i64], row_to_dict)
        .map_err(db_err)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(db_err)?);
    }
    Ok(out)
}

fn create_note(conn: &Connection, mut note: NoteRecord) -> Result<String> {
    if note.id.trim().is_empty() {
        note.id = Uuid::now_v7().to_string();
    }
    let now = now_ms();
    if note.created_at == 0 {
        note.created_at = now;
    }
    if note.modified_at == 0 {
        note.modified_at = note.created_at;
    }
    conn.execute(
        "INSERT INTO notes (id, title, content, created_at, modified_at, deleted)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            note.id,
            note.title,
            note.content,
            note.created_at,
            note.modified_at,
            i32::from(note.deleted),
        ],
    )
    .map_err(db_err)?;
    Ok(note.id)
}

fn row_to_note(row: &Row<'_>) -> rusqlite::Result<NoteRecord> {
    Ok(NoteRecord {
        id: row.get(0)?,
        title: row.get(1)?,
        content: row.get(2)?,
        created_at: row.get(3)?,
        modified_at: row.get(4)?,
        deleted: row.get::<_, i32>(5)? != 0,
    })
}

fn list_notes(conn: &Connection, include_deleted: bool, limit: u64) -> Result<Vec<NoteRecord>> {
    let lim = if limit == 0 { 100 } else { limit.min(1000) } as i64;
    let sql = if include_deleted {
        "SELECT id, title, content, created_at, modified_at, deleted
         FROM notes
         ORDER BY modified_at DESC
         LIMIT ?1"
    } else {
        "SELECT id, title, content, created_at, modified_at, deleted
         FROM notes
         WHERE deleted = 0
         ORDER BY modified_at DESC
         LIMIT ?1"
    };
    let mut stmt = conn.prepare(sql).map_err(db_err)?;
    let rows = stmt.query_map(params![lim], row_to_note).map_err(db_err)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(db_err)?);
    }
    Ok(out)
}

fn local_day_start_ms(date: chrono::NaiveDate) -> Option<i64> {
    use chrono::TimeZone;
    let naive = date.and_hms_opt(0, 0, 0)?;
    chrono::Local
        .from_local_datetime(&naive)
        .earliest()
        .or_else(|| chrono::Local.from_local_datetime(&naive).latest())
        .map(|dt| dt.timestamp_millis())
        .or_else(|| Some(naive.and_utc().timestamp_millis()))
}

fn has_history_in_range(conn: &Connection, start_ms: i64, end_ms: i64) -> Result<bool> {
    let exists: i64 = conn
        .query_row(
            "SELECT EXISTS(
                SELECT 1 FROM history
                WHERE created_at >= ?1 AND created_at < ?2
                LIMIT 1
            )",
            params![start_ms, end_ms],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    Ok(exists != 0)
}

fn stats_streak_days_at(conn: &Connection, at_ms: i64) -> Result<u64> {
    let Some(utc_dt) = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(at_ms) else {
        return Ok(0);
    };
    let today = utc_dt.with_timezone(&chrono::Local).date_naive();
    let Some(yesterday) = today.pred_opt() else {
        return Ok(0);
    };

    let day_has_entry = |day: chrono::NaiveDate| -> Result<bool> {
        let (Some(next), Some(start_ms)) = (day.succ_opt(), local_day_start_ms(day)) else {
            return Ok(false);
        };
        let Some(end_ms) = local_day_start_ms(next) else {
            return Ok(false);
        };
        has_history_in_range(conn, start_ms, end_ms)
    };

    let mut cursor = if day_has_entry(today)? {
        today
    } else if day_has_entry(yesterday)? {
        yesterday
    } else {
        return Ok(0);
    };

    let mut streak = 0_u64;
    for _ in 0..3_650 {
        if !day_has_entry(cursor)? {
            break;
        }
        streak += 1;
        match cursor.pred_opt() {
            Some(prev) => cursor = prev,
            None => break,
        }
    }
    Ok(streak)
}

fn count_notes(conn: &Connection) -> Result<u64> {
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM notes WHERE deleted = 0", [], |r| {
            r.get(0)
        })
        .map_err(db_err)?;
    Ok(count.max(0) as u64)
}

fn get_note(conn: &Connection, id: &str) -> Result<Option<NoteRecord>> {
    conn.query_row(
        "SELECT id, title, content, created_at, modified_at, deleted
         FROM notes
         WHERE id = ?1",
        params![id],
        row_to_note,
    )
    .optional()
    .map_err(db_err)
}

fn insert_polish(conn: &Connection, mut record: PolishRecord) -> Result<String> {
    if record.id.trim().is_empty() {
        record.id = Uuid::now_v7().to_string();
    }
    if record.created_at == 0 {
        record.created_at = now_ms();
    }
    conn.execute(
        "INSERT INTO polish (
            id, created_at, app, instruction, initial_text,
            polished_text, status, processing_ms, undone
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            record.id,
            record.created_at,
            record.app,
            record.instruction,
            record.initial_text,
            record.polished_text,
            record.status,
            record.processing_ms,
            i32::from(record.undone),
        ],
    )
    .map_err(db_err)?;
    Ok(record.id)
}

fn list_recent_polish(conn: &Connection, limit: u64) -> Result<Vec<PolishRecord>> {
    let lim = if limit == 0 { 50 } else { limit.min(500) } as i64;
    let mut stmt = conn
        .prepare(
            "SELECT id, created_at, app, instruction, initial_text,
                    polished_text, status, processing_ms, undone
             FROM polish
             ORDER BY created_at DESC
             LIMIT ?1",
        )
        .map_err(db_err)?;
    let rows = stmt
        .query_map(params![lim], |r| {
            Ok(PolishRecord {
                id: r.get(0)?,
                created_at: r.get(1)?,
                app: r.get(2)?,
                instruction: r.get(3)?,
                initial_text: r.get(4)?,
                polished_text: r.get(5)?,
                status: r.get(6)?,
                processing_ms: r.get(7)?,
                undone: r.get::<_, i32>(8)? != 0,
            })
        })
        .map_err(db_err)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(db_err)?);
    }
    Ok(out)
}

fn create_meeting(conn: &Connection, mut meeting: MeetingRecord) -> Result<String> {
    if meeting.id.trim().is_empty() {
        meeting.id = Uuid::now_v7().to_string();
    }
    if meeting.started_at == 0 {
        meeting.started_at = now_ms();
    }
    conn.execute(
        "INSERT INTO meetings (id, title, started_at, ended_at, audio_path, summary_md, language)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            meeting.id,
            meeting.title,
            meeting.started_at,
            meeting.ended_at,
            meeting.audio_path,
            meeting.summary_md,
            meeting.language,
        ],
    )
    .map_err(db_err)?;
    Ok(meeting.id)
}

fn row_to_meeting(row: &Row<'_>) -> rusqlite::Result<MeetingRecord> {
    Ok(MeetingRecord {
        id: row.get(0)?,
        title: row.get(1)?,
        started_at: row.get(2)?,
        ended_at: row.get(3)?,
        audio_path: row.get(4)?,
        summary_md: row.get(5)?,
        language: row.get(6)?,
    })
}

fn get_meeting(conn: &Connection, id: &str) -> Result<Option<MeetingRecord>> {
    conn.query_row(
        "SELECT id, title, started_at, ended_at, audio_path, summary_md, language
         FROM meetings
         WHERE id = ?1",
        params![id],
        row_to_meeting,
    )
    .optional()
    .map_err(db_err)
}

fn list_meetings(conn: &Connection, limit: u64) -> Result<Vec<MeetingRecord>> {
    let lim = if limit == 0 { 50 } else { limit.min(500) } as i64;
    let mut stmt = conn
        .prepare(
            "SELECT id, title, started_at, ended_at, audio_path, summary_md, language
             FROM meetings
             ORDER BY started_at DESC
             LIMIT ?1",
        )
        .map_err(db_err)?;
    let rows = stmt
        .query_map(params![lim], row_to_meeting)
        .map_err(db_err)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(db_err)?);
    }
    Ok(out)
}

fn delete_meeting(conn: &Connection, id: &str) -> Result<bool> {
    conn.execute(
        "DELETE FROM meeting_segments WHERE meeting_id = ?1",
        params![id],
    )
    .map_err(db_err)?;
    let deleted = conn
        .execute("DELETE FROM meetings WHERE id = ?1", params![id])
        .map_err(db_err)?;
    Ok(deleted > 0)
}

fn add_meeting_segment(conn: &Connection, seg: &MeetingSegment) -> Result<i64> {
    conn.execute(
        "INSERT INTO meeting_segments (meeting_id, start_ms, end_ms, speaker_id, text)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            seg.meeting_id,
            seg.start_ms,
            seg.end_ms,
            seg.speaker_id,
            seg.text
        ],
    )
    .map_err(db_err)?;
    Ok(conn.last_insert_rowid())
}

fn list_meeting_segments(conn: &Connection, meeting_id: &str) -> Result<Vec<MeetingSegment>> {
    let mut stmt = conn
        .prepare(
            "SELECT id, meeting_id, start_ms, end_ms, speaker_id, text
             FROM meeting_segments
             WHERE meeting_id = ?1
             ORDER BY start_ms ASC, id ASC",
        )
        .map_err(db_err)?;
    let rows = stmt
        .query_map(params![meeting_id], |r| {
            Ok(MeetingSegment {
                id: r.get(0)?,
                meeting_id: r.get(1)?,
                start_ms: r.get(2)?,
                end_ms: r.get(3)?,
                speaker_id: r.get(4)?,
                text: r.get(5)?,
            })
        })
        .map_err(db_err)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(db_err)?);
    }
    Ok(out)
}

fn list_speakers(conn: &Connection) -> Result<Vec<SpeakerRecord>> {
    let mut stmt = conn
        .prepare("SELECT id, label, embedding FROM speakers ORDER BY id ASC")
        .map_err(db_err)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(SpeakerRecord {
                id: r.get(0)?,
                label: r.get(1)?,
                embedding: r.get(2)?,
            })
        })
        .map_err(db_err)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(db_err)?);
    }
    Ok(out)
}
