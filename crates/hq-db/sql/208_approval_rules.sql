-- Rules learned from the owner's approvals (docs/security/APPROVAL_RULES.md, W4a of
-- docs/plans/unattended-work.md). A rule says: this command shape, in this project (the
-- repository, never a folder path), to this destination, runs with no card.
--
-- Written only by the owner's answer route. No tool, connector or `_hq_*` argument reaches these
-- tables (`crates/hq-tools/tests/approval_rules_stay_with_the_owner.rs`). Nothing here is sent
-- anywhere (docs/security/ADOPTION_DATA.md).

-- One row per rule ever made. A removed rule keeps its row with `removed_at` set, so a later sync
-- between the owner's devices can let a removal win over an older copy.
CREATE TABLE IF NOT EXISTS approval_rules (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    project      TEXT NOT NULL,
    tool         TEXT NOT NULL,
    shape        TEXT NOT NULL,
    destination  TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    last_used_at INTEGER,
    -- Moves forward every time the rule is used; a rule nobody uses lapses.
    expires_at   INTEGER NOT NULL,
    uses         INTEGER NOT NULL DEFAULT 0,
    removed_at   INTEGER,
    removed_why  TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_approval_rules_live
    ON approval_rules (project, tool, shape, destination) WHERE removed_at IS NULL;

-- How many times the owner approved one shape to one destination in one project, in any chat.
CREATE TABLE IF NOT EXISTS approval_rule_progress (
    project     TEXT NOT NULL,
    tool        TEXT NOT NULL,
    shape       TEXT NOT NULL,
    destination TEXT NOT NULL,
    approvals   INTEGER NOT NULL DEFAULT 0,
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY (project, tool, shape, destination)
);

-- What the governance layer observed when it raised one card: which project and destination the
-- call named, as read from the computer (never from the model's words). A candidate is not a
-- rule. Only the owner's answer to the card turns it into a count or a rule. It belongs to one
-- inbox item, never to a key two cards can share, so a later card (a sub-agent's, a driver's, one
-- raised after `origin` changed) never inherits an offer. A card with no row offers nothing.
CREATE TABLE IF NOT EXISTS approval_rule_candidates (
    item_id      TEXT PRIMARY KEY,
    project      TEXT NOT NULL,
    tool         TEXT NOT NULL,
    shape        TEXT NOT NULL,
    destination  TEXT NOT NULL,
    -- 1 when the call passed the outbound check in a chat that read no outside text: its approval
    -- counts and may earn an offer. 0 means a yes counts nothing.
    countable    INTEGER NOT NULL DEFAULT 0,
    -- 1 when the card offers "always allow this here".
    offered      INTEGER NOT NULL DEFAULT 0,
    created_at   INTEGER NOT NULL
);
