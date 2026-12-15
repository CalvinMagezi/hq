-- Reactive pr_watch: a watch that settles wakes a turn in the chat that made it. `owner_thread` is
-- that chat (NULL for a watch made where no web chat can be woken). One wake row per pull request,
-- outcome, commit and attempt, so a repeated sweep, a second watch of the same pull request or a
-- restart never wakes twice for the same state. `pr_watch_reruns` counts the automatic re-runs of
-- one pull request's commit, which the cap reads. Device only.
ALTER TABLE pr_watches ADD COLUMN owner_thread TEXT;

CREATE TABLE IF NOT EXISTS pr_watch_wakes (
    id TEXT PRIMARY KEY,
    watch_id TEXT NOT NULL,
    owner_thread TEXT,
    repo TEXT NOT NULL,
    number INTEGER NOT NULL,
    -- failed or green.
    outcome TEXT NOT NULL,
    sha TEXT NOT NULL,
    -- Automatic re-runs already made when this failure was read.
    attempt INTEGER NOT NULL DEFAULT 0,
    -- JSON list of the failing check names (empty for green).
    checks TEXT NOT NULL DEFAULT '[]',
    -- JSON list of "repo#n" of the other pull requests of the watch that are not settled green.
    others TEXT NOT NULL DEFAULT '[]',
    host TEXT,
    created_at INTEGER NOT NULL,
    claimed_at INTEGER,
    -- What was done: turn, rerun, exhausted, refused.
    done_as TEXT,
    UNIQUE (repo, number, outcome, sha, attempt)
);
CREATE INDEX IF NOT EXISTS idx_pr_watch_wakes_due ON pr_watch_wakes (claimed_at, created_at);

CREATE TABLE IF NOT EXISTS pr_watch_reruns (
    repo TEXT NOT NULL,
    number INTEGER NOT NULL,
    sha TEXT NOT NULL,
    count INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (repo, number, sha)
);
