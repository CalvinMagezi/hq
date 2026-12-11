-- Model-free watches on the CI of pull requests (`pr_watch` chat tool). One row per watch: the
-- daemon reads the pull requests through the owner's computer every couple of minutes and, when
-- they settle (all green, a failure, or the time limit), posts one line in the main chat and one
-- inbox item. No model call is involved and the chat turn that created the row is already over.
-- Device only.
CREATE TABLE IF NOT EXISTS pr_watches (
    id TEXT PRIMARY KEY,
    -- JSON list of {"repo", "number", "state"}; `state` is what the last read said:
    -- passed, failed, pending, merged, closed or unknown (not read yet).
    prs TEXT NOT NULL,
    -- The computer to read through (as `host_list` names it); NULL is the default host.
    host TEXT,
    -- Unix seconds.
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    next_check_at INTEGER NOT NULL,
    -- watching, green, red, expired, cancelled or unreadable.
    status TEXT NOT NULL DEFAULT 'watching',
    ended_at INTEGER,
    -- Set once a failure has been announced while other pull requests were still running.
    early_red_sent INTEGER NOT NULL DEFAULT 0,
    -- When reads began failing, cleared by the next good read.
    unreadable_since INTEGER,
    last_error TEXT
);
CREATE INDEX IF NOT EXISTS idx_pr_watches_open ON pr_watches (status, next_check_at);
