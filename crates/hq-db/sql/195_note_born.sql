-- Notes HQ made, as opposed to notes it changed. When a note tool is about to write a path that does
-- not exist yet, the runtime notes which agent session is making it, so the owner's Undo on a reply
-- can tell "HQ made this note in this turn" (it goes to the Trash) from "HQ changed a big or old
-- note and no earlier text is kept" (nothing to put back). Written by the runtime from the
-- session, never from anything the model says. Rows are dropped when the owner writes the note,
-- keeps HQ's change, or after 30 days.
CREATE TABLE IF NOT EXISTS note_born (
    path TEXT PRIMARY KEY,
    session_id TEXT NOT NULL,
    born_at TEXT NOT NULL
);
