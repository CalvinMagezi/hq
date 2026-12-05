-- Topics R4: a reply that drew on another topic. One row per (reply, topic it read), written when HQ
-- reads a topic with `topic_read` (or `history_restore` with a #tag) and the reply is saved. It is
-- what the "From <topic>" chip on a reply is built from, and what R5's related topics are counted
-- from. It holds ids only: no message text, and nothing a model is ever shown.
CREATE TABLE IF NOT EXISTS topic_links (
    message_id TEXT NOT NULL REFERENCES chat_messages(message_id) ON DELETE CASCADE,
    thread_id  TEXT NOT NULL REFERENCES chat_threads(thread_id) ON DELETE CASCADE,
    topic_id   TEXT NOT NULL REFERENCES topics(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    PRIMARY KEY (message_id, topic_id)
);
CREATE INDEX IF NOT EXISTS idx_topic_links_topic ON topic_links(topic_id);
