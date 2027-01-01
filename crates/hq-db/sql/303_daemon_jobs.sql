-- One row per background job of the daemon: when it last ran and whether it is failing, so HQ can
-- see a job that stopped without anyone noticing (hq_tools::kept::running). The error is the job's
-- own, kept for the owner's HQ only.
CREATE TABLE IF NOT EXISTS daemon_jobs (
    name          TEXT PRIMARY KEY,
    interval_secs INTEGER NOT NULL,
    seen_at       INTEGER NOT NULL,
    last_run_at   INTEGER,
    last_ok_at    INTEGER,
    failures      INTEGER NOT NULL DEFAULT 0,
    failing_since INTEGER,
    last_error    TEXT,
    skipped       TEXT
);
