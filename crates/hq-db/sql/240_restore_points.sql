-- Restore points: the way back from a command that changed files on a computer. The host keeps
-- the pictures inside the repository (`hq_core::restore_point`); this table is HQ's own record of
-- which commands have one, so the end summary of a walk-away and the chat can offer Undo. It holds
-- no file content and no file names beyond a count. Device only.
CREATE TABLE IF NOT EXISTS restore_points (
    -- The host's own point id (letters and digits).
    id TEXT NOT NULL,
    host TEXT NOT NULL,
    -- The folder the command ran in, as the host knows it.
    cwd TEXT NOT NULL,
    -- The first word or two of the command (`rm`, `git reset`), never its arguments.
    command TEXT NOT NULL,
    changed INTEGER NOT NULL DEFAULT 0,
    head_moved INTEGER NOT NULL DEFAULT 0,
    -- 1 when the call ran under a walk-away charter with no card.
    walk_away INTEGER NOT NULL DEFAULT 0,
    -- ready, undone or partial (an undo that left some files).
    state TEXT NOT NULL DEFAULT 'ready',
    -- Unix seconds.
    created_at INTEGER NOT NULL,
    undone_at INTEGER,
    PRIMARY KEY (host, id)
);
CREATE INDEX IF NOT EXISTS idx_restore_points_created ON restore_points (created_at);
