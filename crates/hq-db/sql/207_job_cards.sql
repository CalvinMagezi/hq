-- Job cards (docs/security/JOB_CARDS.md): what the owner approved for one long job, from their own
-- words before any outside text was read. Written only after the owner approved the exact call
-- (the `job_card` tool runs with the owner-attestation secret); no other path inserts a row.
-- `scope` is the owner's chat as the approval layer names it (`web:<thread>`), which lasts across turns;
-- the runtime sets it, never a value the model sends. `host` is the one computer the job runs on.
CREATE TABLE IF NOT EXISTS job_cards (
    id              TEXT PRIMARY KEY,
    scope           TEXT NOT NULL,
    folder          TEXT NOT NULL,
    host            TEXT NOT NULL,
    repo            TEXT NOT NULL,
    branch          TEXT NOT NULL,
    time_limit_secs INTEGER NOT NULL,
    max_helpers     INTEGER NOT NULL,
    created_at      INTEGER NOT NULL,
    ends_at         INTEGER NOT NULL,
    ended_at        INTEGER,
    ended_why       TEXT
);
CREATE INDEX IF NOT EXISTS idx_job_cards_scope ON job_cards(scope);

-- The helpers a card started. A session here is held to the strict sandbox for good.
CREATE TABLE IF NOT EXISTS job_card_sessions (
    session_id TEXT PRIMARY KEY,
    card_id    TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    -- 0 while the start is under way, 1 once the helper is launched. A start that fails is released.
    confirmed  INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_job_card_sessions_card ON job_card_sessions(card_id);
