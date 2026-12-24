-- The owner's Skip permissions switch (docs/security/SKIP_PERMISSIONS.md): one row per stretch it
-- was on, and what ran under it without a card. Written only by the owner's own route and by
-- "Stop everything". Device only.
CREATE TABLE IF NOT EXISTS skip_permissions (
    id TEXT PRIMARY KEY,
    -- Unix seconds.
    started_at INTEGER NOT NULL,
    -- NULL: on until the owner turns it off.
    ends_at INTEGER,
    ended_at INTEGER,
    -- off, time_up or stop_everything.
    ended_why TEXT
);
CREATE INDEX IF NOT EXISTS idx_skip_permissions_open ON skip_permissions (ended_at, started_at);

-- What the switch decided, newest first in the reader. Never the arguments: a tool name, and for a
-- held or refused step the kind of step it was.
CREATE TABLE IF NOT EXISTS skip_permissions_log (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    at INTEGER NOT NULL,
    tool TEXT NOT NULL,
    -- ran, held or refused.
    verdict TEXT NOT NULL,
    step TEXT NOT NULL DEFAULT ''
);
