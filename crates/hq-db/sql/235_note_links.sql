-- The wikilinks of every note in `note_index`: one row per (note, the name it links to). The
-- target is the lowercased file name without `.md`, the way a wikilink names a note, so a link is
-- resolved to a path only when read (`note_index::links`). Derived from the files like the rest of
-- the note index and kept current by the same reconcile pass. `context_expand` and
-- `context_related` use it so a team's notes, which are not in the concept graph, still lead to
-- each other, in both directions.
CREATE TABLE IF NOT EXISTS note_links (
    source TEXT NOT NULL,
    target TEXT NOT NULL,
    PRIMARY KEY (source, target)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_note_links_target ON note_links(target);
