-- Helpers paused by HQ or the owner (docs/security/JOB_ENVELOPES.md): an anomaly halt, a job's
-- dollar cap reached, or the owner's Pause. A paused helper is stopped (its resume token and
-- worktree are kept) and gets no more work, no publish and no sandbox grant until it is resumed.
-- A row stays after the resume, with `resumed_at` set, as the record of what happened.
CREATE TABLE IF NOT EXISTS helper_pauses (
    session_id TEXT NOT NULL,
    card_id    TEXT,
    -- 'anomaly', 'spend' or 'owner'
    by         TEXT NOT NULL,
    why        TEXT NOT NULL DEFAULT '',
    -- The helper whose Pause took this one with it (a team), so one Resume brings them all back.
    root       TEXT,
    paused_at  INTEGER NOT NULL,
    resumed_at INTEGER
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_helper_pauses_open
    ON helper_pauses (session_id) WHERE resumed_at IS NULL;
