-- Topics R4: when the owner last had the main chat in front of them. A device that shows the chat
-- says so every 20 seconds (the presence frame), and the server writes the time here. Folding a
-- topic by itself never hides a message written after this moment, so a reply that arrived while
-- the owner was away is never folded before they have seen it. One row per chat.
CREATE TABLE IF NOT EXISTS chat_seen (
    thread_id TEXT PRIMARY KEY REFERENCES chat_threads(thread_id) ON DELETE CASCADE,
    seen_at   TEXT NOT NULL
);
