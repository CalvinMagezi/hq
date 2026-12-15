-- State of a native `hq-edge` harness session (`harness_session::edge`). The session itself is an
-- ordinary `harness_sessions` row; this holds what has no column there: the phase of the Rust
-- state machine, the repository and branch, the pull request, the fix attempts, the spend and,
-- when it stopped for a reason, the exact reason.
CREATE TABLE IF NOT EXISTS edge_sessions (
    session_id      TEXT PRIMARY KEY,
    repo            TEXT NOT NULL,
    branch          TEXT NOT NULL,
    task_id         TEXT,
    phase           TEXT NOT NULL,
    checkout_path   TEXT,
    pr_url          TEXT,
    fix_attempts    INTEGER NOT NULL DEFAULT 0,
    max_fixes       INTEGER NOT NULL DEFAULT 3,
    model           TEXT,
    tokens_in       INTEGER NOT NULL DEFAULT 0,
    tokens_out      INTEGER NOT NULL DEFAULT 0,
    cost_usd        REAL NOT NULL DEFAULT 0,
    blocked_reason  TEXT,
    stop_requested  INTEGER NOT NULL DEFAULT 0,
    updated_at      TEXT NOT NULL DEFAULT (datetime('now'))
);

-- Words sent with `harness_session_send` while the machine runs; the next coder turn takes them.
CREATE TABLE IF NOT EXISTS edge_steering (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id  TEXT NOT NULL,
    body        TEXT NOT NULL,
    taken       INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_edge_steering_open ON edge_steering (session_id, taken);
