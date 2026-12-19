-- The pulse (docs: proactive daemon, section 3): one row per chat thread for where its away
-- episode stands, and a ledger of what the pulse did or why it stayed quiet. Ids, counts, times
-- and fixed words only, never chat text. Device only.
CREATE TABLE IF NOT EXISTS pulse_episodes (
    thread         TEXT PRIMARY KEY,
    state          TEXT NOT NULL DEFAULT 'idle',
    hash           TEXT NOT NULL DEFAULT '',
    progress_hash  TEXT NOT NULL DEFAULT '',
    owner_seen_at  INTEGER NOT NULL DEFAULT 0,
    wraps          INTEGER NOT NULL DEFAULT 0,
    tries          INTEGER NOT NULL DEFAULT 0,
    next_try_at    INTEGER NOT NULL DEFAULT 0,
    try_due        INTEGER NOT NULL DEFAULT 0,
    waking_since   INTEGER NOT NULL DEFAULT 0,
    dormant_since  INTEGER NOT NULL DEFAULT 0,
    ask_ref        TEXT,
    urgent         INTEGER NOT NULL DEFAULT 0,
    next_wake_at   INTEGER NOT NULL DEFAULT 0,
    silent_rule    TEXT NOT NULL DEFAULT '',
    updated_at     INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS pulse_ledger (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    thread  TEXT NOT NULL,
    at      INTEGER NOT NULL,
    kind    TEXT NOT NULL,
    detail  TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_pulse_ledger_thread ON pulse_ledger(thread, at);
