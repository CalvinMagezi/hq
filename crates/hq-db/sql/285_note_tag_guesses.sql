-- Tags HQ guessed for an untagged note. A guess lives here and is never written into the note.
-- `hash` is the text it was guessed from, so each version of a note is looked at once.
CREATE TABLE note_tag_guesses (
    path TEXT PRIMARY KEY,
    hash TEXT NOT NULL,
    -- JSON array of tags; empty when no close neighbours agreed.
    tags TEXT NOT NULL,
    guessed_at TEXT NOT NULL
);
