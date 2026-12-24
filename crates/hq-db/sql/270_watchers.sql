-- Model-free watches (`watcher` chat tool): a page, a site, mail, a computer, a vault note, and the
-- phone's own messages, notifications and battery. One row per watch. The daemon looks at what HQ
-- can see; the phone matches its own kinds and reports only that a watch fired, never the message.
-- Device only.
CREATE TABLE IF NOT EXISTS watches (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    -- JSON of `hq_core::watch::Spec`.
    spec TEXT NOT NULL,
    -- What HQ does when it fires, in the owner's words; NULL to only tell them.
    then_prompt TEXT,
    repeats INTEGER NOT NULL DEFAULT 0,
    every_secs INTEGER NOT NULL DEFAULT 0,
    -- Unix seconds.
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    -- "If it has not happened by then, say so." Cleared once said.
    deadline_at INTEGER,
    next_check_at INTEGER NOT NULL,
    -- waiting_phone, watching, done, cancelled or expired.
    status TEXT NOT NULL DEFAULT 'watching',
    ended_at INTEGER,
    -- What the last look saw (hashes and ids, never page or message text).
    state TEXT NOT NULL DEFAULT '{}',
    fired_count INTEGER NOT NULL DEFAULT 0,
    last_fired_at INTEGER,
    -- When looks began failing, cleared by the next good one.
    failing_since INTEGER,
    failure_told INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    -- When the phone turned a message watch on.
    armed_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_watches_open ON watches (status, next_check_at);

-- What a watch had to say, once each, and the turn it asked for.
CREATE TABLE IF NOT EXISTS watch_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    watch_id TEXT NOT NULL,
    at INTEGER NOT NULL,
    -- fired, deadline, expired or unreadable.
    kind TEXT NOT NULL,
    dedup TEXT NOT NULL UNIQUE,
    line TEXT NOT NULL,
    -- NULL when nothing is to be done; pending, claimed, done or dropped.
    then_state TEXT
);
CREATE INDEX IF NOT EXISTS idx_watch_events_then ON watch_events (then_state) WHERE then_state IS NOT NULL;
