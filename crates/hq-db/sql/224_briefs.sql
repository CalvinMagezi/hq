-- The daily briefs (docs/architecture/daily-briefs-2026-12-18.md). One row per slot per
-- owner-local day, either the brief that was built (its structured content in `payload`, a JSON
-- document of at most 4 KB) or the reason none was ('held', with the rule in `held_rule`), so the
-- same pass does not run twice and a quiet day can be told from a broken one.
-- `prev_state` and `prev_snooze_until` let the one Undo put a card back as it was.
-- Device only: titles of tasks appear in `payload` and never leave the owner's own devices.
CREATE TABLE briefs (
    id TEXT PRIMARY KEY,
    day TEXT NOT NULL,
    slot TEXT NOT NULL CHECK (slot IN ('morning', 'midday', 'evening')),
    built_at INTEGER NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('new', 'acked', 'snoozed', 'skipped', 'expired', 'held')),
    held_rule TEXT,
    signature TEXT NOT NULL DEFAULT '',
    payload TEXT NOT NULL DEFAULT '{}',
    notice INTEGER NOT NULL DEFAULT 0,
    item_id TEXT,
    snooze_until INTEGER,
    acted_at INTEGER,
    prev_state TEXT,
    prev_snooze_until INTEGER,
    UNIQUE (day, slot)
);
CREATE INDEX briefs_built_at ON briefs (built_at);

-- Tasks the owner put on tomorrow morning's brief from the evening one.
CREATE TABLE brief_carry (
    task_id TEXT PRIMARY KEY,
    day TEXT NOT NULL
);

-- Tasks the owner crossed off the suggestions: kept out until `until` (unix seconds).
CREATE TABLE brief_dismissed (
    task_id TEXT PRIMARY KEY,
    until INTEGER NOT NULL
);
