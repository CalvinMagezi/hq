-- One row per helper that HQ tried to move to another lane. The row is written before the failed
-- session is stopped and settled once the move has finished, so a move cut off by the session
-- supervisor's 60-second sweep timeout (its future dropped between "tried" and "moved") is found
-- on the next sweep and retried or reported, instead of being dropped without a trace.
-- `nonce` is the tail of the replacement's session id, fixed by the failed session's id, so a
-- retry can never start a second replacement: it either finds the one that landed or starts the
-- same id again. Safe on a fresh database and on one that never moved a helper.
CREATE TABLE IF NOT EXISTS failover_attempts (
    session_id TEXT PRIMARY KEY,
    nonce TEXT NOT NULL,
    -- started | moved | declined | gave_up
    status TEXT NOT NULL,
    -- How many times the move was begun.
    tries INTEGER NOT NULL DEFAULT 1,
    -- The failure that began it, as JSON (kind, line, broad, keychain).
    failure TEXT NOT NULL,
    replacement_id TEXT,
    -- HQ's own words about how it ended, never screen text.
    note TEXT,
    started_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_failover_attempts_status ON failover_attempts (status);
