-- Durable automated fix round counter per task or pull request (HQ-FLEET-001).
-- Keyed by round_key (e.g. `pr:owner/repo#42` or `task:HQ-123`) so the 2-round
-- cap persists across guardian rebuilds and daemon restarts.

CREATE TABLE IF NOT EXISTS auto_fix_rounds (
    round_key  TEXT PRIMARY KEY,
    rounds     INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
);
