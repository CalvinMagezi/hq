-- Charters (docs/security/CHARTERS.md): what the owner approved for one piece of work, from their
-- own words before any outside text was read. Written only after the owner approved the exact call
-- (the `charter` tool runs with the owner-attestation secret); no other path inserts a row.
-- `scope` is the owner's chat as the approval layer names it (`web:<thread>`), which lasts across
-- turns; the runtime sets it, never a value the model sends. The lists are JSON arrays of text.
-- There is no dollar column that governs: `metered_soft_cents` is a soft line for metered lanes
-- only, and NULL (the default) means metered lanes are the last fallback and the owner is told.
CREATE TABLE IF NOT EXISTS charters (
    id                  TEXT PRIMARY KEY,
    scope               TEXT NOT NULL,
    goal                TEXT NOT NULL,
    done                TEXT NOT NULL DEFAULT '[]',
    hosts               TEXT NOT NULL DEFAULT '[]',
    folders             TEXT NOT NULL DEFAULT '[]',
    repos               TEXT NOT NULL DEFAULT '[]',
    tasks               TEXT NOT NULL DEFAULT '[]',
    classes             TEXT NOT NULL,
    expected            TEXT NOT NULL DEFAULT '[]',
    reserve_percent     REAL NOT NULL,
    pace_to             TEXT NOT NULL DEFAULT 'warn',
    metered_soft_cents  INTEGER,
    helpers_at_once     INTEGER NOT NULL,
    no_progress_turns   INTEGER NOT NULL,
    time_limit_secs     INTEGER NOT NULL,
    created_at          INTEGER NOT NULL,
    ends_at             INTEGER NOT NULL,
    ended_at            INTEGER,
    ended_why           TEXT,
    -- The progress fields the pulse hashes each turn, and how many turns in a row left them alone.
    progress_hash       TEXT,
    no_progress_count   INTEGER NOT NULL DEFAULT 0,
    -- When a lane next resets, if every lane is out of room (the ladder's timed wake).
    next_wake_at        INTEGER,
    wait_line           TEXT
);
CREATE INDEX IF NOT EXISTS idx_charters_scope ON charters(scope);

-- A grant the owner answered "for this charter": a tool and an argument pattern. It lives and ends
-- with its charter, and never covers anything on the floor (`hq_core::charter::Floor`).
CREATE TABLE IF NOT EXISTS charter_grants (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    charter_id   TEXT NOT NULL,
    tool         TEXT NOT NULL,
    -- A JSON object: argument name to the exact value, or a prefix ending in `*`.
    pattern      TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    uses         INTEGER NOT NULL DEFAULT 0,
    last_used_at INTEGER,
    UNIQUE (charter_id, tool, pattern)
);

-- Everything a charter covered, left to the owner or ended on, append-only like the envelope log.
-- Targets name a class, tool, repository, branch or host, never a secret or a path under one.
CREATE TABLE IF NOT EXISTS charter_audit (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    charter_id TEXT NOT NULL,
    at         INTEGER NOT NULL,
    class      TEXT NOT NULL,
    tool       TEXT NOT NULL,
    subject    TEXT NOT NULL DEFAULT '',
    verdict    TEXT NOT NULL,
    why        TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_charter_audit_charter ON charter_audit (charter_id, id);
CREATE TRIGGER IF NOT EXISTS charter_audit_no_update
BEFORE UPDATE ON charter_audit
BEGIN
    SELECT RAISE(ABORT, 'charter_audit is append-only');
END;
CREATE TRIGGER IF NOT EXISTS charter_audit_no_recent_delete
BEFORE DELETE ON charter_audit
WHEN OLD.at > CAST(strftime('%s', 'now') AS INTEGER) - 90 * 86400
BEGIN
    SELECT RAISE(ABORT, 'charter_audit rows are kept 90 days');
END;
