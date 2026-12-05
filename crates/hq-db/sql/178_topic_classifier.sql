-- Topics R4: how far the classifier has read the main chat. It sorts messages that belong to no
-- topic in batches, and only once: a message it left loose (a greeting, a one-off question) stays
-- loose, so the same text is never sent to a model twice. `(upto_created_at, upto_rowid)` is the
-- place of the newest message of the last batch, the order the chat is read in.
CREATE TABLE IF NOT EXISTS topic_classified (
    thread_id       TEXT PRIMARY KEY REFERENCES chat_threads(thread_id) ON DELETE CASCADE,
    upto_created_at TEXT NOT NULL,
    upto_rowid      INTEGER NOT NULL,
    updated_at      TEXT NOT NULL
);
