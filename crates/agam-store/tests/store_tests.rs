use std::time::Instant;

use agam_core::RetentionPolicy;
use agam_store::{
    DictionaryEntry, HistoryFilter, HistoryRecord, MeetingRecord, MeetingSegment, NoteRecord,
    PolishRecord, Store, day_string_from_ms,
};

#[tokio::test]
async fn migration_and_wal_mode_on_file_db() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("agam.sqlite3");

    let store = Store::open(&db_path).await.expect("open file store");
    assert_eq!(store.schema_version().await.expect("version"), 2);
    assert_eq!(
        store
            .journal_mode()
            .await
            .expect("journal_mode")
            .to_lowercase(),
        "wal"
    );

    // Reopening should be idempotent.
    drop(store);
    let store2 = Store::open(&db_path).await.expect("reopen file store");
    assert_eq!(store2.schema_version().await.expect("version"), 2);
    assert_eq!(store2.count_history(true).await.expect("count"), 0);
}

#[tokio::test]
async fn history_crud_fts_sync_and_special_char_queries() {
    let store = Store::open_in_memory().await.expect("open");

    let mut r1 = HistoryRecord::new("um hello kubernetes cluster", "Hello Kubernetes cluster.");
    r1.app = "Code".into();
    r1.duration_ms = 3_000;
    r1.audio_opus = Some(vec![1, 2, 3, 4]);
    let id1 = store.insert_history(r1).await.expect("insert r1");

    let mut r2 = HistoryRecord::new("quick brown fox", "Quick brown fox.");
    r2.app = "Slack".into();
    r2.duration_ms = 2_000;
    let id2 = store.insert_history(r2).await.expect("insert r2");

    // Get with and without audio blob.
    let fetched_no_audio = store
        .get_history(&id1, false)
        .await
        .expect("get")
        .expect("exists");
    assert!(fetched_no_audio.audio_opus.is_none());
    let fetched_with_audio = store
        .get_history(&id1, true)
        .await
        .expect("get")
        .expect("exists");
    assert_eq!(fetched_with_audio.audio_opus, Some(vec![1, 2, 3, 4]));

    // FTS matches final_text and asr_text.
    let page = store
        .list_history(HistoryFilter {
            query: Some("kubernetes".into()),
            limit: 10,
            ..Default::default()
        })
        .await
        .expect("search");
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, id1);

    // Update edited_text (does not break FTS).
    assert!(
        store
            .update_edited_text(&id1, Some("Hello K8s cluster.".into()))
            .await
            .expect("update edited")
    );
    let edited = store
        .get_history(&id1, false)
        .await
        .expect("get")
        .expect("exists");
    assert_eq!(edited.edited_text.as_deref(), Some("Hello K8s cluster."));

    // Archive filter.
    assert!(
        store
            .set_history_archived(&id2, true)
            .await
            .expect("archive")
    );
    assert_eq!(store.count_history(false).await.expect("active"), 1);
    assert_eq!(store.count_history(true).await.expect("all"), 2);

    let archived_page = store
        .list_history(HistoryFilter {
            archived: Some(true),
            limit: 10,
            ..Default::default()
        })
        .await
        .expect("archived");
    assert_eq!(archived_page.total, 1);
    assert_eq!(archived_page.items[0].id, id2);

    // Special-character / hostile FTS queries must never error.
    for q in [
        "\"unclosed quote",
        "kubernetes OR NOT AND",
        "col:value foo-bar C++",
        "NEAR/2 (test)",
        "***",
        "   ",
        "kuber*",
    ] {
        let res = store
            .list_history(HistoryFilter {
                query: Some(q.into()),
                limit: 10,
                ..Default::default()
            })
            .await;
        assert!(res.is_ok(), "query {q:?} failed: {res:?}");
    }

    // Delete syncs FTS5 index via trigger.
    assert!(store.delete_history(&id1).await.expect("delete"));
    let after_delete = store
        .list_history(HistoryFilter {
            query: Some("kubernetes".into()),
            limit: 10,
            ..Default::default()
        })
        .await
        .expect("search after delete");
    assert_eq!(after_delete.total, 0);
}

#[tokio::test]
async fn fts_search_10k_rows_under_50ms() {
    let store = Store::open_in_memory().await.expect("open");

    let apps = ["Code", "Slack", "Chrome", "Outlook", "Terminal"];
    let mut batch = Vec::with_capacity(10_000);
    let base_ts = 1_700_000_000_000i64;
    for i in 0..10_000usize {
        let text = if i % 250 == 0 {
            format!(
                "Architecture review note {i}: migrate telemetry pipeline to zephyrmesh quorum cluster"
            )
        } else {
            format!(
                "Daily dictation sample {i}: ship incremental feature flags and verify latency budgets"
            )
        };
        let mut rec = HistoryRecord::new(text.clone(), text);
        rec.created_at = base_ts + (i as i64) * 1_000;
        rec.app = apps[i % apps.len()].to_string();
        rec.duration_ms = 2_500;
        batch.push(rec);
    }

    let inserted = store
        .insert_history_batch(batch)
        .await
        .expect("batch insert");
    assert_eq!(inserted, 10_000);

    let start = Instant::now();
    let page = store
        .list_history(HistoryFilter {
            query: Some("zephyrmesh quorum".into()),
            limit: 25,
            ..Default::default()
        })
        .await
        .expect("fts search");
    let elapsed = start.elapsed();

    println!(
        "10k-row FTS5 search latency: {:.2} ms (matches={})",
        elapsed.as_secs_f64() * 1000.0,
        page.total
    );
    assert_eq!(page.total, 40);
    assert_eq!(page.items.len(), 25);
    assert!(
        elapsed.as_millis() < 50,
        "FTS5 search took {:?}, expected < 50 ms",
        elapsed
    );
}

#[tokio::test]
async fn concurrent_multi_task_writer_stress() {
    let store = Store::open_in_memory().await.expect("open");
    let tasks = 16usize;
    let per_task = 25usize;

    let mut handles = Vec::with_capacity(tasks);
    for t in 0..tasks {
        let s = store.clone();
        handles.push(tokio::spawn(async move {
            for i in 0..per_task {
                let mut rec = HistoryRecord::new(
                    format!("worker {t} item {i}"),
                    format!("Worker {t} item {i}."),
                );
                rec.app = format!("App{t}");
                rec.duration_ms = 1_500;
                s.insert_history(rec).await.expect("concurrent insert");
            }
        }));
    }

    for h in handles {
        h.await.expect("join");
    }

    let total = store.count_history(true).await.expect("count");
    assert_eq!(total, (tasks * per_task) as u64);
}

#[tokio::test]
async fn retention_pruning_policies() {
    let store = Store::open_in_memory().await.expect("open");
    let now = 1_750_000_000_000i64;
    let day_ms = 86_400_000i64;

    let mut old_rec = HistoryRecord::new("old", "old");
    old_rec.created_at = now - 40 * day_ms;
    old_rec.audio_opus = Some(vec![0xAA; 16]);
    let old_id = store.insert_history(old_rec).await.expect("insert old");

    let mut mid_rec = HistoryRecord::new("mid", "mid");
    mid_rec.created_at = now - 10 * day_ms;
    mid_rec.audio_opus = Some(vec![0xBB; 16]);
    let mid_id = store.insert_history(mid_rec).await.expect("insert mid");

    let mut new_rec = HistoryRecord::new("new", "new");
    new_rec.created_at = now - day_ms;
    new_rec.audio_opus = Some(vec![0xCC; 16]);
    let new_id = store.insert_history(new_rec).await.expect("insert new");

    assert_eq!(
        store
            .prune_audio_blobs_at(RetentionPolicy::Forever, now)
            .await
            .expect("forever"),
        0
    );

    assert_eq!(
        store
            .prune_audio_blobs_at(RetentionPolicy::Days(30), now)
            .await
            .expect("days 30"),
        1
    );
    assert!(
        store
            .get_history(&old_id, true)
            .await
            .expect("get")
            .unwrap()
            .audio_opus
            .is_none()
    );
    assert!(
        store
            .get_history(&mid_id, true)
            .await
            .expect("get")
            .unwrap()
            .audio_opus
            .is_some()
    );

    assert_eq!(
        store
            .prune_audio_blobs_at(RetentionPolicy::Never, now)
            .await
            .expect("never"),
        2
    );
    assert!(
        store
            .get_history(&new_id, true)
            .await
            .expect("get")
            .unwrap()
            .audio_opus
            .is_none()
    );
}

#[tokio::test]
async fn stats_auto_increment_and_wpm() {
    let store = Store::open_in_memory().await.expect("open");
    let day_ts = 1_740_000_000_000i64;
    let day = day_string_from_ms(day_ts);

    let mut r = HistoryRecord::new(
        "one two three four five six seven eight nine ten",
        "One two three four five six seven eight nine ten.",
    );
    r.created_at = day_ts;
    r.duration_ms = 5_000; // 10 words / (5/60 min) = 120 WPM
    // Baseline 40 WPM -> 10 words = 15s typing -> saved 10s
    store.insert_history(r).await.expect("insert");

    let rows = store.query_stats_range(&day, &day).await.expect("range");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].words, 10);
    assert_eq!(rows[0].dictations, 1);
    assert_eq!(rows[0].time_saved_s, 10);

    let summary = store.stats_totals(&day, &day).await.expect("totals");
    assert_eq!(summary.total_words, 10);
    assert_eq!(summary.total_dictations, 1);
    assert_eq!(summary.total_time_saved_s, 10);
    assert!((summary.avg_wpm - 120.0).abs() < 0.1);
}

#[tokio::test]
async fn dictionary_notes_polish_meetings_speakers_crud() {
    let store = Store::open_in_memory().await.expect("open");

    // Dictionary & snippets.
    store
        .upsert_dictionary(DictionaryEntry::new("agam", "Agam"))
        .await
        .expect("upsert word");
    store
        .upsert_dictionary(DictionaryEntry::new("k8s", "Kubernetes"))
        .await
        .expect("upsert word 2");
    store
        .upsert_dictionary(DictionaryEntry::snippet("sig", "Best regards, Team"))
        .await
        .expect("upsert snippet");
    assert!(store.increment_dictionary_used("agam").await.expect("used"));
    assert!(store.increment_dictionary_seen("k8s").await.expect("seen"));

    assert_eq!(store.list_dictionary(false).await.expect("all").len(), 3);
    assert_eq!(
        store.list_dictionary(true).await.expect("snippets").len(),
        1
    );
    let hot = store.top_hotwords(2).await.expect("hotwords");
    assert_eq!(hot[0].phrase, "agam");
    assert_eq!(hot[0].freq_used, 1);
    assert!(store.delete_dictionary("k8s").await.expect("delete"));

    // Notes.
    let note_id = store
        .create_note(NoteRecord::new("Draft", "Initial content"))
        .await
        .expect("create note");
    assert!(
        store
            .update_note(&note_id, "Final", "Updated content")
            .await
            .expect("update note")
    );
    let note = store
        .get_note(&note_id)
        .await
        .expect("get")
        .expect("exists");
    assert_eq!(note.title, "Final");
    assert!(store.soft_delete_note(&note_id).await.expect("soft delete"));
    assert!(
        store
            .list_notes(false, 10)
            .await
            .expect("active")
            .is_empty()
    );
    assert_eq!(
        store
            .list_notes(true, 10)
            .await
            .expect("with deleted")
            .len(),
        1
    );

    // Polish.
    let polish_id = store
        .insert_polish(PolishRecord::new(
            "Outlook",
            "Make concise",
            "very long text",
            "short text",
            "succeeded",
            420,
        ))
        .await
        .expect("insert polish");
    assert!(
        store
            .mark_polish_undone(&polish_id, true)
            .await
            .expect("undo")
    );
    let recent = store.list_recent_polish(10).await.expect("recent");
    assert_eq!(recent.len(), 1);
    assert!(recent[0].undone);

    // Speakers & Meetings.
    let spk_id = store
        .create_speaker("Speaker 1", Some(vec![1, 2, 3, 4]))
        .await
        .expect("create speaker");
    assert!(store.rename_speaker(spk_id, "Alice").await.expect("rename"));
    assert!(
        store
            .update_speaker_embedding(spk_id, Some(vec![5, 6, 7, 8]))
            .await
            .expect("update emb")
    );
    let speakers = store.list_speakers().await.expect("list speakers");
    assert_eq!(speakers.len(), 1);
    assert_eq!(speakers[0].label, "Alice");
    assert_eq!(speakers[0].embedding, Some(vec![5, 6, 7, 8]));

    let meeting_id = store
        .create_meeting(MeetingRecord::new("Weekly Sync"))
        .await
        .expect("create meeting");
    store
        .add_meeting_segment(MeetingSegment {
            id: 0,
            meeting_id: meeting_id.clone(),
            start_ms: 2_000,
            end_ms: 5_000,
            speaker_id: Some(spk_id),
            text: "Second line".into(),
        })
        .await
        .expect("seg 2");
    store
        .add_meeting_segment(MeetingSegment {
            id: 0,
            meeting_id: meeting_id.clone(),
            start_ms: 0,
            end_ms: 1_500,
            speaker_id: None,
            text: "First line".into(),
        })
        .await
        .expect("seg 1");

    assert!(
        store
            .finish_meeting(&meeting_id, 1_750_000_060_000, Some("/tmp/m".into()))
            .await
            .expect("finish")
    );
    assert!(
        store
            .update_meeting_summary(&meeting_id, "# Summary\nGreat sync.")
            .await
            .expect("summary")
    );

    let m = store
        .get_meeting(&meeting_id)
        .await
        .expect("get")
        .expect("exists");
    assert_eq!(m.summary_md.as_deref(), Some("# Summary\nGreat sync."));
    assert_eq!(m.audio_path.as_deref(), Some("/tmp/m"));
    assert!(m.ended_at.is_some());

    let segs = store
        .list_meeting_segments(&meeting_id)
        .await
        .expect("segments");
    assert_eq!(segs.len(), 2);
    assert_eq!(segs[0].text, "First line");
    assert_eq!(segs[1].text, "Second line");
    assert_eq!(segs[1].speaker_id, Some(spk_id));

    assert!(store.delete_meeting(&meeting_id).await.expect("delete"));
    assert!(
        store
            .get_meeting(&meeting_id)
            .await
            .expect("get deleted")
            .is_none()
    );
    assert!(
        store
            .list_meeting_segments(&meeting_id)
            .await
            .expect("segments deleted")
            .is_empty()
    );
    assert!(
        !store
            .delete_meeting(&meeting_id)
            .await
            .expect("delete missing")
    );
}

#[tokio::test]
async fn query_plans_use_indexes_instead_of_full_table_scans() {
    let store = Store::open_in_memory().await.expect("open");
    let plans = store.explain_query_plans().await.expect("plans");
    let map: std::collections::HashMap<_, _> = plans.into_iter().collect();

    let stats_plan = map.get("stats_totals_range").expect("stats plan");
    assert!(
        stats_plan.contains("idx_history_created_at"),
        "expected stats_totals_range to use idx_history_created_at, got: {stats_plan}"
    );

    let home_plan = map.get("list_history_home").expect("home plan");
    assert!(
        home_plan.contains("idx_history_archived_created"),
        "expected list_history_home to use idx_history_archived_created, got: {home_plan}"
    );

    let prune_plan = map.get("prune_audio_blobs").expect("prune plan");
    assert!(
        prune_plan.contains("idx_history_audio_created"),
        "expected prune_audio_blobs to use idx_history_audio_created, got: {prune_plan}"
    );
}

fn local_noon_ms(days_ago: i64) -> i64 {
    use chrono::TimeZone;
    let date = chrono::Local::now().date_naive() - chrono::Duration::days(days_ago);
    let naive = date.and_hms_opt(12, 0, 0).expect("valid noon");
    chrono::Local
        .from_local_datetime(&naive)
        .earliest()
        .expect("local datetime")
        .timestamp_millis()
}

fn make_entry_at(id: &str, created_at: i64, text: &str) -> HistoryRecord {
    let mut rec = HistoryRecord::new(text, text);
    rec.id = id.to_string();
    rec.created_at = created_at;
    rec.app = "Test".to_string();
    rec.asr_engine = "whisper-base".to_string();
    rec.llm_engine = "rules".to_string();
    rec.status = "inserted".to_string();
    rec
}

#[tokio::test]
async fn streak_days_handles_empty_consecutive_yesterday_and_gaps() {
    let store = Store::open_in_memory().await.expect("open");
    assert_eq!(store.stats_streak_days().await.expect("empty streak"), 0);

    // Entry 3 days ago only -> streak is 0 (broken).
    store
        .insert_history(make_entry_at("d3", local_noon_ms(3), "old note"))
        .await
        .expect("insert d3");
    assert_eq!(store.stats_streak_days().await.expect("stale streak"), 0);

    // Entries yesterday, 2 days ago, and 3 days ago (d3 above) -> streak stays alive at 3!
    store
        .insert_history(make_entry_at("d1", local_noon_ms(1), "yesterday"))
        .await
        .expect("insert d1");
    store
        .insert_history(make_entry_at("d2", local_noon_ms(2), "two days ago"))
        .await
        .expect("insert d2");
    assert_eq!(
        store.stats_streak_days().await.expect("yesterday streak"),
        3
    );

    // Add today -> consecutive days {0, 1, 2, 3} => streak = 4.
    store
        .insert_history(make_entry_at("d0", local_noon_ms(0), "today"))
        .await
        .expect("insert d0");
    assert_eq!(store.stats_streak_days().await.expect("4-day streak"), 4);

    // Day 6 far behind a gap (day 4, 5 missing) must not extend the streak.
    store
        .insert_history(make_entry_at("d6", local_noon_ms(6), "across gap"))
        .await
        .expect("insert d6");
    assert_eq!(store.stats_streak_days().await.expect("gap-bounded"), 4);
}

#[tokio::test]
async fn count_notes_excludes_soft_deleted_records() {
    let store = Store::open_in_memory().await.expect("open");
    assert_eq!(store.count_notes().await.expect("empty count"), 0);

    let id1 = store
        .create_note(NoteRecord {
            id: String::new(),
            title: "First".into(),
            content: "hello".into(),
            created_at: 0,
            modified_at: 0,
            deleted: false,
        })
        .await
        .expect("create note 1");
    let _id2 = store
        .create_note(NoteRecord {
            id: String::new(),
            title: "Second".into(),
            content: "world".into(),
            created_at: 0,
            modified_at: 0,
            deleted: false,
        })
        .await
        .expect("create note 2");
    assert_eq!(store.count_notes().await.expect("count 2"), 2);

    assert!(store.soft_delete_note(&id1).await.expect("soft delete"));
    assert_eq!(store.count_notes().await.expect("count 1"), 1);
}

#[tokio::test]
async fn stats_totals_aligns_with_local_calendar_day() {
    use chrono::TimeZone;
    let store = Store::open_in_memory().await.expect("open");
    // 00:30 local time (would fall on previous UTC day in positive-offset zones like IST).
    let date = chrono::Local::now().date_naive();
    let naive = date.and_hms_opt(0, 30, 0).expect("valid 00:30");
    let ts_ms = chrono::Local
        .from_local_datetime(&naive)
        .earliest()
        .expect("local datetime")
        .timestamp_millis();
    let day = day_string_from_ms(ts_ms);
    let mut rec = make_entry_at("local-midnight", ts_ms, "one two three four");
    rec.duration_ms = 2_000;
    store.insert_history(rec).await.expect("insert");

    let totals = store.stats_totals(&day, &day).await.expect("totals");
    assert_eq!(totals.total_words, 4);
    assert_eq!(totals.total_dictations, 1);
    assert!(totals.total_duration_ms >= 2_000);
    assert_eq!(store.stats_streak_days().await.expect("streak"), 1);
}
