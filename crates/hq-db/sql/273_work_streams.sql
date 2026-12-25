-- Work streams (docs/WORK_STREAMS.md): a job given while the main chat was still replying runs
-- beside it in a chat of its own. One row per such chat.
CREATE TABLE IF NOT EXISTS work_streams (
    thread_id TEXT PRIMARY KEY,
    -- The main chat it was split from and reports back to.
    home_thread TEXT NOT NULL,
    -- The owner's message there that started it.
    fork_message_id TEXT NOT NULL,
    title TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'running',
    created_at TEXT NOT NULL,
    ended_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_work_streams_status ON work_streams(status, created_at);
