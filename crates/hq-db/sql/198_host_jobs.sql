-- Long commands the owner approved to run in the background on one of their computers
-- (`host_run` with `background: true`). The command runs in a pane of that computer's host; this
-- row is how the daemon knows to look for its end, post one line in the main chat, and remove the
-- pane a day later. Device only.
CREATE TABLE IF NOT EXISTS host_jobs (
    -- The pane's name on the host (`job-...`).
    pane TEXT NOT NULL,
    host TEXT NOT NULL,
    cwd TEXT NOT NULL,
    -- The command as the approval card showed it.
    command TEXT NOT NULL,
    -- Unix seconds.
    started_at INTEGER NOT NULL,
    ended_at INTEGER,
    exit_code INTEGER,
    -- 'exited', 'gone' (the pane disappeared before an exit was seen) or 'lost' (the host never
    -- answered again).
    end_reason TEXT,
    -- Unix seconds the pane was removed from the host, after the owner had a day to read it.
    removed_at INTEGER,
    PRIMARY KEY (host, pane)
);
CREATE INDEX IF NOT EXISTS idx_host_jobs_open ON host_jobs (ended_at, removed_at);
