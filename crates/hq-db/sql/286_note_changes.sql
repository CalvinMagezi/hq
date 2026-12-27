-- What changed in the notes, in order, so a returning agent asks for only what is new.
-- Rows are only added. The one exception: a change first seen by the file watcher gets its author
-- when the tool that made it records the same version a moment later.
CREATE TABLE note_changes (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    path       TEXT NOT NULL,
    kind       TEXT NOT NULL CHECK (kind IN ('written', 'moved', 'removed')),
    -- NULL when nobody is known: an editor, a sync, a shell.
    actor      TEXT,
    at         TEXT NOT NULL,
    hash       TEXT,
    -- Why, in the writer's words.
    reason     TEXT,
    from_path  TEXT,
    area       TEXT NOT NULL,
    -- The note was marked private, kept so a note that is gone is still held back.
    private    INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX note_changes_path ON note_changes (path, seq);

-- How far each returning reader has confirmed reading.
CREATE TABLE note_change_readers (
    reader       TEXT PRIMARY KEY,
    seen_seq     INTEGER NOT NULL,
    confirmed_at TEXT NOT NULL
);
