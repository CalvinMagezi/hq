-- What a topic has been seen with (docs/plans/topic-context-switching.md, section 5): notes a turn
-- opened or wrote while the router was sure the owner was in that topic (`note_seen`), and other
-- topics the router kept finding close behind it (`co_focus`).
--
-- Derived and device-only, like `topic_route_log`: it holds vault paths and topic ids, never text,
-- and dropping it loses a hint, never a note or a message. It is *not* membership. A note belongs
-- to a topic only when the owner binds it (the Vault's own tables); this says what HQ saw used
-- together, and the card labels it that way.
CREATE TABLE IF NOT EXISTS topic_edges (
    topic_id TEXT NOT NULL REFERENCES topics(id) ON DELETE CASCADE,
    kind     TEXT NOT NULL CHECK (kind IN ('note_seen', 'co_focus')),
    -- A vault-relative path (`note_seen`) or a topic id (`co_focus`).
    ref      TEXT NOT NULL,
    weight   INTEGER NOT NULL DEFAULT 1,
    first_at TEXT NOT NULL,
    last_at  TEXT NOT NULL,
    PRIMARY KEY (topic_id, kind, ref)
);
CREATE INDEX IF NOT EXISTS idx_topic_edges_last ON topic_edges(topic_id, kind, last_at);
