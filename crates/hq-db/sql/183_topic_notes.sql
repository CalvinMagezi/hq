-- Vault V3: notes and folders on a topic (docs/TOPICS_CONTRACT.md section 10).
--
-- A note joins a topic three ways: a task of the topic's initiative links it (`task_links`, read
-- live, never copied here), it sits in a folder the owner bound (`topic_folders`, read live from
-- `note_index`), or the owner added it by hand. Only the owner's own decisions are stored in
-- `topic_notes`: an addition (`owner`) and a removal (`removed`). A removal is remembered so a task
-- or folder never brings the note back; the owner adding it again replaces the row.
--
-- `note_ref` is the note's vault-relative path, the same form `task_links` and `note_index` use.
-- A move through HQ's tools rewrites it (`topics::notes::note_moved`); a note moved outside HQ
-- leaves its row pointing at a path that is no longer listed, which hides it until the path is
-- used again. Nothing here is read by a model.
CREATE TABLE IF NOT EXISTS topic_notes (
    topic_id   TEXT NOT NULL REFERENCES topics(id) ON DELETE CASCADE,
    note_ref   TEXT NOT NULL,
    source     TEXT NOT NULL CHECK (source IN ('owner', 'removed')),
    created_at TEXT NOT NULL,
    PRIMARY KEY (topic_id, note_ref)
);
CREATE INDEX IF NOT EXISTS idx_topic_notes_ref ON topic_notes(note_ref);

-- A folder the owner bound to a topic. It covers the folders below it. A folder may be bound to
-- more than one topic.
CREATE TABLE IF NOT EXISTS topic_folders (
    folder_path TEXT NOT NULL,
    topic_id    TEXT NOT NULL REFERENCES topics(id) ON DELETE CASCADE,
    created_at  TEXT NOT NULL,
    PRIMARY KEY (folder_path, topic_id)
);
CREATE INDEX IF NOT EXISTS idx_topic_folders_topic ON topic_folders(topic_id);
