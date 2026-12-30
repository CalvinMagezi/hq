-- Goals (`hq_core::goal`, `src/goals.rs`). The database holds a goal's state; its vault note
-- holds the reasoning. A goal's version goes up when the owner starts, edits or stops it, so a
-- save made under an older version is refused.
CREATE TABLE IF NOT EXISTS goals (
    id TEXT PRIMARY KEY,
    number INTEGER NOT NULL UNIQUE,
    state TEXT NOT NULL CHECK (state IN ('draft', 'clarifying', 'ready', 'active',
        'waiting_on_owner', 'waiting_outside', 'paused', 'met', 'dropped')),
    spec TEXT NOT NULL,
    thread_id TEXT,
    initiative_id TEXT,
    note_path TEXT,
    version INTEGER NOT NULL DEFAULT 1,
    review_on INTEGER,
    ends_on INTEGER,
    -- 'none', 'asked' or 'answered': the First three card.
    first_three TEXT NOT NULL DEFAULT 'none',
    -- A list goal holds items past the fifth until the First three card is answered.
    cap_items INTEGER NOT NULL DEFAULT 0,
    -- Why no new work starts just now (running work finishes), or NULL.
    hold_new TEXT,
    stalled_passes INTEGER NOT NULL DEFAULT 0,
    last_score INTEGER NOT NULL DEFAULT 0,
    fingerprint TEXT NOT NULL DEFAULT '',
    plan_due INTEGER NOT NULL DEFAULT 0,
    post_cursor INTEGER NOT NULL DEFAULT 0,
    starts_used INTEGER NOT NULL DEFAULT 0,
    pause_reason TEXT,
    -- A change waiting for the owner's yes, as the whole spec it would become.
    pending TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    started_at INTEGER,
    closed_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_goals_initiative ON goals(initiative_id);
CREATE INDEX IF NOT EXISTS idx_goals_state ON goals(state);

-- What each done line reads now, and whether it passed.
CREATE TABLE IF NOT EXISTS goal_lines (
    goal_id TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,
    line INTEGER NOT NULL,
    value INTEGER NOT NULL DEFAULT 0,
    passed INTEGER NOT NULL DEFAULT 0,
    failures INTEGER NOT NULL DEFAULT 0,
    paused INTEGER NOT NULL DEFAULT 0,
    detail TEXT NOT NULL DEFAULT '',
    -- Hashes of the check's frozen files, taken at Start.
    frozen TEXT NOT NULL DEFAULT '{}',
    checked_at INTEGER,
    PRIMARY KEY (goal_id, line)
);

-- The tasks of a goal. Only HQ's planner adds one.
CREATE TABLE IF NOT EXISTS goal_tasks (
    task_id TEXT PRIMARY KEY,
    goal_id TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,
    line INTEGER NOT NULL,
    skill TEXT NOT NULL,
    -- 1 for a thing the goal counts (a person, a pull request), 0 for a step towards it.
    item INTEGER NOT NULL DEFAULT 0,
    -- 1 for the item HQ plants with a source that does not support it, to test the checker.
    why TEXT NOT NULL DEFAULT '',
    claim_version INTEGER NOT NULL DEFAULT 0,
    evidence TEXT NOT NULL DEFAULT '[]',
    verified_at INTEGER,
    send_backs INTEGER NOT NULL DEFAULT 0,
    dropped INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_goal_tasks_goal ON goal_tasks(goal_id);

-- The board: five kinds of post, each about a task or a done line.
CREATE TABLE IF NOT EXISTS goal_posts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    goal_id TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('finding', 'handoff', 'blocked', 'question', 'tried_failed')),
    body TEXT NOT NULL,
    post TEXT NOT NULL,
    author TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_goal_posts_goal ON goal_posts(goal_id, id);

-- What happened, one line each: the record the goal page and the note are built from.
CREATE TABLE IF NOT EXISTS goal_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    goal_id TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    text TEXT NOT NULL,
    at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_goal_events_goal ON goal_events(goal_id, id);

-- Helpers HQ started for a goal, so it can close its own when a step or the goal ends.
CREATE TABLE IF NOT EXISTS goal_helpers (
    session_id TEXT PRIMARY KEY,
    goal_id TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,
    task_id TEXT NOT NULL,
    purpose TEXT NOT NULL CHECK (purpose IN ('work', 'review')),
    started_at INTEGER NOT NULL,
    ended_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_goal_helpers_goal ON goal_helpers(goal_id, ended_at);
