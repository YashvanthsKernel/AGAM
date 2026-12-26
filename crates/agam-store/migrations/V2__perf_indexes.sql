-- Agam SQLite schema v2: performance indexes for Home list, stats range, and blob pruning.

-- Covers default Home query: WHERE archived = 0 ORDER BY created_at DESC LIMIT ?
CREATE INDEX IF NOT EXISTS idx_history_archived_created
    ON history(archived, created_at DESC);

-- Partial index so 60s retention pruning touches only rows that actually store audio blobs.
CREATE INDEX IF NOT EXISTS idx_history_audio_created
    ON history(created_at)
    WHERE audio_opus IS NOT NULL;
