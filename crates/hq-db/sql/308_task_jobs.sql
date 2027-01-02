-- Conditional work on a task (`hq_db::tasks::jobs`): the facts it needs, what a device must have,
-- and which claim may hand in its result. A task with no row here behaves as before.
CREATE TABLE IF NOT EXISTS task_jobs (
    task_id          TEXT PRIMARY KEY REFERENCES tasks(id),
    -- JSON array of fact names that must be known before the work can start.
    needs            TEXT NOT NULL DEFAULT '[]',
    -- JSON object of `hq_core::capability::Job` fields, read by the placement dry run.
    requires         TEXT NOT NULL DEFAULT '{}',
    -- 1: running the step twice does no harm, so a lost claim may simply be taken again.
    replay_safe      INTEGER NOT NULL DEFAULT 0,
    -- What a checkpoint is written in. A checkpoint in another format is not resumed.
    format           TEXT NOT NULL DEFAULT '',
    budget_bytes     INTEGER,
    bytes_moved      INTEGER NOT NULL DEFAULT 0,
    -- The fencing token: one more for every claim.
    fence            INTEGER NOT NULL DEFAULT 0,
    -- The highest fence whose lost claim the owner has looked at and cleared for another try.
    reconciled_fence INTEGER NOT NULL DEFAULT 0,
    checkpoint       TEXT,
    cancelled_at     TEXT,
    delivered_key    TEXT,
    delivered_inputs TEXT
);

-- Which lease holds which fence. Keyed by the lease's token hash, which stays with it when a
-- silent lease resumes.
CREATE TABLE IF NOT EXISTS task_job_claims (
    task_id    TEXT NOT NULL REFERENCES tasks(id),
    fence      INTEGER NOT NULL,
    token_hash TEXT NOT NULL,
    -- The inputs as they stood at the claim. A result computed from older ones is refused.
    inputs     TEXT NOT NULL,
    PRIMARY KEY (task_id, fence)
);

-- Accepted results by idempotency key, so the same one sent again gets the same answer.
CREATE TABLE IF NOT EXISTS task_job_results (
    task_id     TEXT NOT NULL REFERENCES tasks(id),
    idem_key    TEXT NOT NULL,
    fence       INTEGER NOT NULL,
    digest      TEXT NOT NULL,
    accepted_at TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (task_id, idem_key)
);

-- Evidence the jobs wait on, such as one measurement. `revision` NULL means it was withdrawn.
CREATE TABLE IF NOT EXISTS job_facts (
    name        TEXT PRIMARY KEY,
    revision    TEXT,
    source      TEXT NOT NULL DEFAULT '',
    recorded_by TEXT NOT NULL DEFAULT 'unknown',
    recorded_at TEXT NOT NULL DEFAULT (datetime('now'))
);
