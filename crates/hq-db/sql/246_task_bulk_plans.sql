-- Bulk park, unpark, archive and restore of tasks in two steps (`task_bulk`).
--
-- A preview picks the tasks, stores the plan with the version each task had, and hands back a
-- plan id and a hash of what it holds. Applying runs that plan once: a task that changed since
-- the preview is skipped and reported, never the whole batch. The plan row stays afterwards so
-- the whole batch can be undone in one call, and so a ledger or a person can ask what one
-- batch did.
CREATE TABLE IF NOT EXISTS task_bulk_plans (
    id            TEXT PRIMARY KEY,
    action        TEXT NOT NULL CHECK (action IN ('park', 'unpark', 'archive', 'restore')),
    actor         TEXT NOT NULL,
    reason        TEXT,
    plan_hash     TEXT NOT NULL,
    -- JSON list of {id, display_id, title, version}, in the order they are applied.
    items         TEXT NOT NULL,
    item_count    INTEGER NOT NULL,
    state         TEXT NOT NULL DEFAULT 'previewed'
                  CHECK (state IN ('previewed', 'applied', 'undone')),
    created_at    TEXT NOT NULL DEFAULT (datetime('now')),
    -- When apply started and finished (UTC `YYYY-MM-DD HH:MM:SS`), so an undo can tell which
    -- archived tasks this batch archived.
    applied_from  TEXT,
    applied_to    TEXT,
    -- JSON list of the task ids the apply changed, in the order it changed them.
    changed       TEXT,
    undone_at     TEXT,
    undone_by     TEXT
);
CREATE INDEX IF NOT EXISTS idx_task_bulk_plans_created ON task_bulk_plans(created_at);
