-- Bulk trash, move, restore, tag and front matter changes on notes, in two steps (`vault_bulk`).
--
-- A preview picks the notes, stores the plan with the hash each note had, and hands back a plan
-- id and a hash of what it holds. Applying runs that plan once: a note that changed since the
-- preview is skipped and reported, never the whole batch. `results` keeps what the apply did
-- (where each note went, or the text it replaced) so the batch can be taken back in one call.
-- Rows are dropped after 30 days, the time a trashed note is kept.
CREATE TABLE IF NOT EXISTS vault_bulk_plans (
    id            TEXT PRIMARY KEY,
    action        TEXT NOT NULL
                  CHECK (action IN ('trash', 'move', 'restore', 'tag', 'frontmatter')),
    actor         TEXT NOT NULL,
    -- JSON of what the action changes: the folder moved to, tags, keys.
    change        TEXT NOT NULL,
    plan_hash     TEXT NOT NULL,
    -- JSON list of {path, hash, to?}, in the order they are applied.
    items         TEXT NOT NULL,
    state         TEXT NOT NULL DEFAULT 'previewed'
                  CHECK (state IN ('previewed', 'applied', 'undone')),
    created_at    TEXT NOT NULL DEFAULT (datetime('now')),
    applied_at    TEXT,
    -- JSON list of what was done, one entry per note changed.
    results       TEXT
);
CREATE INDEX IF NOT EXISTS idx_vault_bulk_plans_created ON vault_bulk_plans(created_at);
