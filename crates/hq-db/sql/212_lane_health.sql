-- A coding lane that just failed for a reason a retry would share (its sign-in was refused, it hit
-- a usage limit, its own sandbox would not start) sits out of automatic routing until
-- `cooldown_until` (unix seconds). A passing helper check on the same computer clears it early.
-- `reason` is fixed words HQ wrote, never text the agent printed.
CREATE TABLE IF NOT EXISTS lane_health (
    host           TEXT NOT NULL,
    harness        TEXT NOT NULL,
    cooldown_until INTEGER NOT NULL,
    reason         TEXT NOT NULL DEFAULT '',
    kind           TEXT NOT NULL CHECK (kind IN ('auth', 'quota', 'sandbox')),
    updated_at     INTEGER NOT NULL,
    PRIMARY KEY (host, harness)
);
