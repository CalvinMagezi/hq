-- The owner's spending cap for one desk (a harness session), and whether the desk is paused at it.
-- Written only by the owner's web routes and the pause check; no tool or model path reaches it.
-- `step_usd` is the amount "raise" adds each time, the cap the owner first set.
CREATE TABLE IF NOT EXISTS desk_caps (
    session_id TEXT PRIMARY KEY,
    cap_usd REAL NOT NULL,
    step_usd REAL NOT NULL,
    paused INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
);
