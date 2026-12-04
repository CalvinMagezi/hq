-- The build each host last said it runs, and whether it answered, so HQ can tell the owner's chat
-- which computers are up and whether their versions match its own without looking each turn.
-- One row per host, rewritten by the periodic check and by the host update tool. Device only.
CREATE TABLE IF NOT EXISTS host_builds (
    host TEXT PRIMARY KEY,
    -- The build last read from the host; kept while it is unreachable.
    version TEXT NOT NULL DEFAULT '',
    git_sha TEXT NOT NULL DEFAULT '',
    reachable INTEGER NOT NULL DEFAULT 0,
    -- Unix seconds of the last look, answered or not.
    checked_at INTEGER NOT NULL,
    -- Unix seconds of the last look that was answered.
    answered_at INTEGER
);
