-- Apps that read notes (docs/APP_NOTES.md). One row per key the owner made for an app: the folders
-- it may read and the one folder it may write. Only the key's SHA-256 is kept.
CREATE TABLE app_note_keys (
    id              TEXT PRIMARY KEY,
    name            TEXT NOT NULL,
    key_hash        TEXT NOT NULL,
    folders         TEXT NOT NULL,
    inbox           TEXT NOT NULL,
    include_private INTEGER NOT NULL DEFAULT 0,
    created_at      INTEGER NOT NULL,
    last_used_at    INTEGER,
    -- Why the key is on hold, if it is. A held key is refused: a database restored from a copy does
    -- not know about a key removed after the copy was taken.
    hold            TEXT
);

-- What an app sent to its inbox, so a resend never makes a second note and an edit made in HQ is
-- never overwritten. Held by inbox folder, not by key: one app cannot see another's rows, and a new
-- key for the same inbox carries on where the old one stopped.
CREATE TABLE app_note_items (
    inbox        TEXT NOT NULL,
    client_id    TEXT NOT NULL,
    path         TEXT NOT NULL,
    file_hash    TEXT NOT NULL,
    picture_hash TEXT,
    request_hash TEXT NOT NULL,
    updated_at   INTEGER NOT NULL,
    PRIMARY KEY (inbox, client_id)
);
