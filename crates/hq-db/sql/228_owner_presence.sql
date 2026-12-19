-- When the owner was last seen, per device (the proactive pulse reads the newest).
-- One row per device, rewritten at most once a minute. A time and a kind, never content.
-- Device only.
CREATE TABLE IF NOT EXISTS owner_presence (
    device       TEXT PRIMARY KEY,
    last_seen_at INTEGER NOT NULL,
    kind         TEXT NOT NULL
);
