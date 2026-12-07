-- Topics: what the quiet-time tidy-up did and what it cost. One row per model call the classifier
-- or the summary writer made (`classify_call`, `summary_call`, so a daily cap can count them) and
-- per result worth telling the owner about (`new` topics made from loose chat, `folded` stretches
-- folded while away, `filed` loose messages put under a topic). `events` holds the topic event ids
-- Undo takes; `noticed_at` is when the one-line notice in the chat counted the row.
CREATE TABLE IF NOT EXISTS topic_tidy_log (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    thread_id  TEXT NOT NULL REFERENCES chat_threads(thread_id) ON DELETE CASCADE,
    at         TEXT NOT NULL,
    kind       TEXT NOT NULL CHECK (kind IN ('classify_call', 'summary_call', 'new', 'folded', 'filed')),
    messages   INTEGER NOT NULL DEFAULT 0,
    topics     INTEGER NOT NULL DEFAULT 0,
    events     TEXT NOT NULL DEFAULT '[]',
    noticed_at TEXT
);
CREATE INDEX IF NOT EXISTS topic_tidy_log_kind_at ON topic_tidy_log (thread_id, kind, at);
