-- Handoffs: finished work that waits for the owner's one tap (docs/HANDOFFS.md).
--
-- A handoff is the staging step for work that is not code: HQ builds the thing in a staging place
-- (a vault note, a draft, a shadow ledger), records the choices it made on its own, and leaves one
-- decision. Each staged handoff has one inbox item (source `handoff`, dedup key `handoff:<id>`);
-- the owner's Approve on that item, or on the Decision Desk, is what applies it.
--
-- Written by the `handoff` tool (staging, withdrawing) and by the owner's answer route (settling).
-- Nothing here is sent anywhere.
CREATE TABLE IF NOT EXISTS handoffs (
    id           TEXT PRIMARY KEY,
    kind         TEXT NOT NULL,
    title        TEXT NOT NULL,
    summary      TEXT NOT NULL,
    -- JSON array of strings: the choices HQ made on its own.
    assumptions  TEXT NOT NULL DEFAULT '[]',
    -- Vault-relative path of the staged note, and where the tap files it (both optional).
    staged_path  TEXT,
    target_path  TEXT,
    -- 1 when the tap replaces the note at target_path (the old one goes to the trash).
    replace_target INTEGER NOT NULL DEFAULT 0,
    -- Kind-specific JSON, checked by the kind's own code.
    payload      TEXT NOT NULL DEFAULT '{}',
    -- The project or client tag the work belongs to.
    project      TEXT,
    -- A key the staging session chose, so staging again replaces the older version.
    stage_key    TEXT,
    -- Who staged it: 'chat', 'helper:<session>' or 'task:<id>', taken from the runtime.
    staged_by    TEXT NOT NULL,
    -- 1 when the session had read outside text: the card says so.
    tainted      INTEGER NOT NULL DEFAULT 0,
    state        TEXT NOT NULL DEFAULT 'staged',
    item_id      TEXT,
    created_at   INTEGER NOT NULL,
    decided_at   INTEGER,
    -- One line of what the tap did, or why it did nothing.
    result       TEXT
);
CREATE INDEX IF NOT EXISTS idx_handoffs_state ON handoffs (state, created_at);
CREATE INDEX IF NOT EXISTS idx_handoffs_key ON handoffs (stage_key) WHERE stage_key IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_handoffs_item ON handoffs (item_id) WHERE item_id IS NOT NULL;
