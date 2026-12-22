-- The other names a note answers to (`aliases:` in its front matter), beside `note_links`. A
-- wikilink may use one, so finding what links to a note from the index needs them. Derived from
-- the files like the rest of the note index and kept by the same reconcile pass
-- (`note_index::links`).
CREATE TABLE IF NOT EXISTS note_aliases (
    path TEXT NOT NULL,
    alias TEXT NOT NULL,
    PRIMARY KEY (path, alias)
) WITHOUT ROWID;

-- A note that moved outside HQ is recognised by its text (`note_index::moves`).
CREATE INDEX IF NOT EXISTS idx_sync_state_content_hash ON sync_state (content_hash);
