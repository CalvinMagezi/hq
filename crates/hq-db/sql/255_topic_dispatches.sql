-- A prompt the main chat passed to a topic's chat, so one line can come back when it ends.
CREATE TABLE IF NOT EXISTS topic_dispatches (
    id                TEXT PRIMARY KEY,
    topic_id          TEXT NOT NULL,
    thread_id         TEXT NOT NULL,
    status            TEXT NOT NULL DEFAULT 'running'
                      CHECK (status IN ('running', 'done', 'failed', 'stopped')),
    created_at        TEXT NOT NULL,
    ended_at          TEXT
);

CREATE INDEX IF NOT EXISTS idx_topic_dispatches_running
    ON topic_dispatches(thread_id) WHERE status = 'running';
