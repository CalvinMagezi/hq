-- Topic routing (docs/plans/topic-context-switching.md): which topic each owner message was about,
-- worked out on the device with no model call, and a vector per topic to compare a message with.
--
-- Everything here is derived and device-only. It holds ids, scores and counts, never message text
-- (the vectors are of a topic's own name, summary and task titles). Nothing here is sent anywhere,
-- shown to a model or backed up: dropping both tables loses a guess, never a message.

-- One vector per topic, from its signature text. `sig_hash` says which text it was made from, so a
-- changed summary or task title is embedded again and a stale vector is never used.
CREATE TABLE IF NOT EXISTS topic_vectors (
    topic_id   TEXT PRIMARY KEY REFERENCES topics(id) ON DELETE CASCADE,
    model      TEXT NOT NULL,
    sig_hash   TEXT NOT NULL,
    vector     BLOB NOT NULL,
    updated_at TEXT NOT NULL
);

-- One row per routed owner message. The router's own choice (`primary_topic`), the choice it would
-- have made without the explicit signal (`blind_topic`, so every message sent from inside a topic is
-- a free label), and the topic of the message before (`carry_topic`). The carry-over for the next
-- message is read from the newest row here, so deleting messages (an edit or a regenerate) takes
-- their rows, and the focus, with them.
CREATE TABLE IF NOT EXISTS topic_route_log (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    thread_id       TEXT NOT NULL REFERENCES chat_threads(thread_id) ON DELETE CASCADE,
    message_id      TEXT NOT NULL REFERENCES chat_messages(message_id) ON DELETE CASCADE,
    created_at      TEXT NOT NULL,
    mode            TEXT NOT NULL,
    band            TEXT NOT NULL CHECK (band IN ('certain', 'confident', 'maybe', 'none')),
    primary_topic   TEXT,
    primary_score   REAL,
    secondary_topic TEXT,
    secondary_score REAL,
    blind_topic     TEXT,
    blind_score     REAL,
    explicit_topic  TEXT,
    carry_topic     TEXT,
    -- Bit 1 explicit, 2 entity, 4 words, 8 meaning, 16 carried over, 32 helper waiting or running.
    signals         INTEGER NOT NULL DEFAULT 0,
    topics_seen     INTEGER NOT NULL DEFAULT 0,
    words           INTEGER NOT NULL DEFAULT 0,
    gap_minutes     INTEGER,
    embedded        INTEGER NOT NULL DEFAULT 0,
    latency_ms      INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_topic_route_log_thread ON topic_route_log(thread_id, id);
CREATE INDEX IF NOT EXISTS idx_topic_route_log_message ON topic_route_log(message_id);
