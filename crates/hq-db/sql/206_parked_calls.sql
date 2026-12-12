-- A tool call that asked the owner and was still unanswered after the turn's wait: parked, so the
-- turn carries on and a new turn starts when the owner answers. One row per approval request
-- (`dedup_key`). Written by the governance layer and read by the web server; no tool reaches it.
-- Holds the call as it was shown on the card (never the runtime's `_hq_*` keys), kept on this device.
CREATE TABLE IF NOT EXISTS parked_calls (
    id TEXT PRIMARY KEY,
    scope TEXT NOT NULL,
    dedup_key TEXT NOT NULL UNIQUE,
    -- The request (value item) this row parks. A new request for the same call is a new row's worth.
    item_id TEXT,
    tool TEXT NOT NULL,
    args_json TEXT NOT NULL,
    -- The chat had read outside text when the call was parked (checked again before it runs).
    tainted INTEGER NOT NULL DEFAULT 0,
    -- parked | resuming | resumed | declined | expired | retired | cancelled | spent
    status TEXT NOT NULL DEFAULT 'parked',
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    settled_at INTEGER,
    -- When a pass took the row to report on it; a row stuck taking for minutes is given back.
    claimed_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_parked_calls_status ON parked_calls(status);
