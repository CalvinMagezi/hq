-- Routines: recurring prompts the owner wrote that ask the model at a clock time or on an
-- interval and answer in the one main chat. A rule belongs to no chat. `anchor_at` is the moment
-- the rule was made, edited or resumed: nothing planned before it is ever run, which is how a
-- pause or an edit takes back runs no turn has started yet. `notes_path` is the optional page
-- (one vault note) that the rule's own runs write for their later runs.
CREATE TABLE IF NOT EXISTS routines (
    id          TEXT PRIMARY KEY,
    title       TEXT NOT NULL,
    prompt      TEXT NOT NULL,
    schedule    TEXT NOT NULL,
    tz          TEXT NOT NULL,
    status      TEXT NOT NULL CHECK (status IN ('active', 'paused', 'ended')),
    notes_path  TEXT,
    expires_at  INTEGER,
    anchor_at   INTEGER NOT NULL,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    last_run_at INTEGER,
    last_result TEXT
);

-- One row per planned run. The primary key is what makes a run unique: claiming the same planned
-- time twice inserts nothing, so a restart, a second process or a clock that went backwards never
-- starts the same run twice. `folded` counts the earlier planned times this run stands for.
CREATE TABLE IF NOT EXISTS routine_runs (
    routine_id  TEXT NOT NULL REFERENCES routines(id) ON DELETE CASCADE,
    planned_at  INTEGER NOT NULL,
    folded      INTEGER NOT NULL DEFAULT 0,
    state       TEXT NOT NULL CHECK (state IN ('claimed', 'running', 'done', 'failed', 'lost')),
    claimed_at  INTEGER NOT NULL,
    finished_at INTEGER,
    result      TEXT,
    PRIMARY KEY (routine_id, planned_at)
);
