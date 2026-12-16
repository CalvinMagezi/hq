-- Crash and network-drop resume for `hq-edge` sessions, and the offline dispatch queue.
--
-- One checkpoint row per live session, rewritten after every coder step: the phase to resume
-- from, the branch, the attempt, what the coder changed (`patches`, a JSON list of whole-file
-- writes and deletes, so a lost checkout can be rebuilt from the repository cache) and the
-- content hashes of the tree as cloned (`baseline`), so the next snapshot still knows what is new.
CREATE TABLE IF NOT EXISTS edge_checkpoints (
    session_id  TEXT PRIMARY KEY,
    phase       TEXT NOT NULL,
    branch      TEXT NOT NULL,
    attempt     INTEGER NOT NULL DEFAULT 0,
    patches     TEXT NOT NULL DEFAULT '[]',
    baseline    TEXT NOT NULL DEFAULT '{}',
    updated_at  TEXT NOT NULL DEFAULT (datetime('now'))
);

-- Bytes the session pulled over the network (repository clone and fetch), shown on its status
-- and events.
ALTER TABLE edge_sessions ADD COLUMN bytes_transferred INTEGER NOT NULL DEFAULT 0;

-- hq-edge tasks asked for while the machine was offline. `status` is pending, dispatched or
-- failed; a dispatched row names the session it became.
CREATE TABLE IF NOT EXISTS edge_offline_queue (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    args          TEXT NOT NULL,
    repo          TEXT,
    status        TEXT NOT NULL DEFAULT 'pending',
    attempts      INTEGER NOT NULL DEFAULT 0,
    last_error    TEXT,
    session_id    TEXT,
    created_at    TEXT NOT NULL DEFAULT (datetime('now')),
    dispatched_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_edge_offline_queue_pending ON edge_offline_queue (status, id);
