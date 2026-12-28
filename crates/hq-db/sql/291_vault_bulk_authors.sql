-- `vault_bulk` gained `authors` (give notes back a lost writer). The list of actions is checked by
-- the database and SQLite cannot widen a check in place, so the table is made again without one:
-- the tool already refuses a word it does not know.
CREATE TABLE IF NOT EXISTS vault_bulk_plans_next (
    id            TEXT PRIMARY KEY,
    action        TEXT NOT NULL,
    actor         TEXT NOT NULL,
    change        TEXT NOT NULL,
    plan_hash     TEXT NOT NULL,
    items         TEXT NOT NULL,
    state         TEXT NOT NULL DEFAULT 'previewed'
                  CHECK (state IN ('previewed', 'applied', 'undone')),
    created_at    TEXT NOT NULL DEFAULT (datetime('now')),
    applied_at    TEXT,
    results       TEXT
);
INSERT OR IGNORE INTO vault_bulk_plans_next
    SELECT id, action, actor, change, plan_hash, items, state, created_at, applied_at, results
      FROM vault_bulk_plans;
DROP TABLE vault_bulk_plans;
ALTER TABLE vault_bulk_plans_next RENAME TO vault_bulk_plans;
CREATE INDEX IF NOT EXISTS idx_vault_bulk_plans_created ON vault_bulk_plans(created_at);
