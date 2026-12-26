-- Agam SQLite schema v1 (clean-room design)

CREATE TABLE history (
    id           TEXT PRIMARY KEY,
    created_at   INTEGER NOT NULL,
    app          TEXT NOT NULL DEFAULT '',
    window_title TEXT,
    url          TEXT,
    language     TEXT,
    asr_engine   TEXT NOT NULL DEFAULT '',
    llm_engine   TEXT NOT NULL DEFAULT '',
    asr_text     TEXT NOT NULL DEFAULT '',
    cleaned_text TEXT NOT NULL DEFAULT '',
    final_text   TEXT NOT NULL DEFAULT '',
    edited_text  TEXT,
    status       TEXT NOT NULL DEFAULT 'pasted',
    duration_ms  INTEGER NOT NULL DEFAULT 0,
    speech_ms    INTEGER NOT NULL DEFAULT 0,
    words        INTEGER NOT NULL DEFAULT 0,
    lat_asr_ms   INTEGER NOT NULL DEFAULT 0,
    lat_llm_ms   INTEGER NOT NULL DEFAULT 0,
    lat_total_ms INTEGER NOT NULL DEFAULT 0,
    audio_opus   BLOB,
    archived     INTEGER NOT NULL DEFAULT 0
);

CREATE VIRTUAL TABLE history_fts USING fts5(
    final_text,
    asr_text,
    content='history',
    content_rowid='rowid'
);

CREATE TRIGGER history_ai AFTER INSERT ON history BEGIN
    INSERT INTO history_fts(rowid, final_text, asr_text)
    VALUES (new.rowid, new.final_text, new.asr_text);
END;

CREATE TRIGGER history_ad AFTER DELETE ON history BEGIN
    INSERT INTO history_fts(history_fts, rowid, final_text, asr_text)
    VALUES ('delete', old.rowid, old.final_text, old.asr_text);
END;

CREATE TRIGGER history_au AFTER UPDATE OF final_text, asr_text ON history BEGIN
    INSERT INTO history_fts(history_fts, rowid, final_text, asr_text)
    VALUES ('delete', old.rowid, old.final_text, old.asr_text);
    INSERT INTO history_fts(rowid, final_text, asr_text)
    VALUES (new.rowid, new.final_text, new.asr_text);
END;

CREATE TABLE dictionary (
    phrase         TEXT PRIMARY KEY,
    replacement    TEXT NOT NULL,
    is_snippet     INTEGER NOT NULL DEFAULT 0,
    manually_added INTEGER NOT NULL DEFAULT 0,
    freq_used      INTEGER NOT NULL DEFAULT 0,
    freq_seen      INTEGER NOT NULL DEFAULT 0,
    last_used      INTEGER,
    last_seen      INTEGER
);

CREATE TABLE notes (
    id          TEXT PRIMARY KEY,
    title       TEXT NOT NULL DEFAULT '',
    content     TEXT NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL,
    modified_at INTEGER NOT NULL,
    deleted     INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE polish (
    id            TEXT PRIMARY KEY,
    created_at    INTEGER NOT NULL,
    app           TEXT NOT NULL DEFAULT '',
    instruction   TEXT NOT NULL DEFAULT '',
    initial_text  TEXT NOT NULL DEFAULT '',
    polished_text TEXT NOT NULL DEFAULT '',
    status        TEXT NOT NULL DEFAULT '',
    processing_ms INTEGER NOT NULL DEFAULT 0,
    undone        INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE meetings (
    id         TEXT PRIMARY KEY,
    title      TEXT NOT NULL DEFAULT '',
    started_at INTEGER NOT NULL,
    ended_at   INTEGER,
    audio_path TEXT,
    summary_md TEXT,
    language   TEXT
);

CREATE TABLE speakers (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    label     TEXT NOT NULL,
    embedding BLOB
);

CREATE TABLE meeting_segments (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
    start_ms   INTEGER NOT NULL,
    end_ms     INTEGER NOT NULL,
    speaker_id INTEGER REFERENCES speakers(id) ON DELETE SET NULL,
    text       TEXT NOT NULL
);

CREATE TABLE stats_daily (
    day          TEXT PRIMARY KEY,
    words        INTEGER NOT NULL DEFAULT 0,
    dictations   INTEGER NOT NULL DEFAULT 0,
    time_saved_s INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX idx_history_created_at ON history(created_at DESC);
CREATE INDEX idx_history_archived ON history(archived);
CREATE INDEX idx_polish_created_at ON polish(created_at DESC);
CREATE INDEX idx_meeting_segments_meeting_start ON meeting_segments(meeting_id, start_ms);
