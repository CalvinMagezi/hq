-- One row per outside agent that calls HQ with its own key: a Codex on the laptop, a Claude in a
-- cloud chat, a Gemini on the phone. The key is shown once and only its hash is kept. `profile`
-- names the tool set (`hq_db::principals::PROFILES`); it has no CHECK so a later profile needs no
-- table rebuild.
CREATE TABLE principals (
    id           TEXT PRIMARY KEY,
    label        TEXT NOT NULL,
    vendor       TEXT NOT NULL DEFAULT 'other',
    surface      TEXT NOT NULL DEFAULT 'other',
    profile      TEXT NOT NULL,
    key_hash     TEXT NOT NULL UNIQUE,
    key_hint     TEXT NOT NULL,
    state        TEXT NOT NULL DEFAULT 'active' CHECK (state IN ('active', 'paused', 'revoked')),
    created_at   TEXT NOT NULL DEFAULT (datetime('now')),
    last_used_at TEXT,
    revoked_at   TEXT
);
