-- Helper starts that found every slot taken (`agent_host.max_live_helpers`). HQ runs each one by
-- itself when a slot frees.
CREATE TABLE IF NOT EXISTS helper_waits (
    id        INTEGER PRIMARY KEY,
    thread_id TEXT NOT NULL,
    since     INTEGER NOT NULL,
    -- The start exactly as the chat asked for it. NULL: HQ may not keep or run this one by
    -- itself, so the chat is only told that a slot is free.
    args      TEXT,
    -- How governance ran that start, so it runs the same way later.
    narrowed  INTEGER NOT NULL DEFAULT 0,
    approved  INTEGER NOT NULL DEFAULT 0,
    -- Set while HQ is running it. The row stays, so a stop pressed meanwhile can remove it.
    claimed   INTEGER NOT NULL DEFAULT 0
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_helper_waits_once
    ON helper_waits(thread_id, IFNULL(args, ''));
