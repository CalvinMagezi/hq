-- The app lock: one PIN the owner sets so a lost phone does not open HQ, and so Private chats stay
-- out of search until the PIN is typed. One row at most. Only an Argon2id hash of the PIN is kept.
-- `failures` and `blocked_until` live here, not in memory, so restarting HQ does not reset the
-- wait after wrong guesses.
CREATE TABLE IF NOT EXISTS app_lock (
    id            INTEGER PRIMARY KEY CHECK (id = 1),
    pin_hash      BLOB NOT NULL,
    salt          BLOB NOT NULL,
    failures      INTEGER NOT NULL DEFAULT 0,
    blocked_until TEXT,
    updated_at    TEXT NOT NULL
);
