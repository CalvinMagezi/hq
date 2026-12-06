-- Standing rules HQ suggests from what the owner typed ("use pnpm, not npm", "always give dates as
-- 2026-12-05"), and what became of each.
--
-- A rule sentence is the owner's own typed words, found by a fixed set of patterns with no model
-- (`hq_memory::rules`). It starts as a candidate, becomes a suggestion once it is stated as
-- lasting or has come up on two different days, and goes live only when the owner presses Keep:
-- Keep is what writes it into the pinned note `_system/STANDING_RULES.md`. `repeats` counts the
-- times the owner said the same thing again after keeping it, which is how the weekly digest can
-- say whether a rule worked.
--
-- Stays on the device, like the rest of the adoption data (`docs/security/ADOPTION_DATA.md`).
-- Dropping the table loses the suggestions and the counts; the kept rules stay in the note.
CREATE TABLE IF NOT EXISTS standing_rules (
    id             TEXT PRIMARY KEY,
    text           TEXT NOT NULL,
    -- The content words of `text`, sorted and space separated, for telling the same rule apart.
    key            TEXT NOT NULL,
    -- Whether the rule forbids something ("don't", "never", "instead of"); "use X" and "never use
    -- X" share words but are not the same rule.
    negated        INTEGER NOT NULL DEFAULT 0,
    status         TEXT NOT NULL DEFAULT 'candidate'
                   CHECK (status IN ('candidate', 'suggested', 'kept', 'dropped')),
    -- Said as lasting ("always", "from now on"), so it needs no second day.
    stated         INTEGER NOT NULL DEFAULT 0,
    first_seen     INTEGER NOT NULL,
    last_seen      INTEGER NOT NULL,
    days_seen      INTEGER NOT NULL DEFAULT 1,
    -- The UTC day number of the last sighting, so one day counts once.
    last_day       INTEGER NOT NULL,
    suggested_at   INTEGER,
    decided_at     INTEGER,
    kept_at        INTEGER,
    repeats        INTEGER NOT NULL DEFAULT 0,
    last_repeat_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_standing_rules_status ON standing_rules(status);
