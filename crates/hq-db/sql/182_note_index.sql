-- One row per listed note under Notebooks: what the Vault's lists need (recent, work, review,
-- pins, counts) without walking the disk. Derived from the files, like `vault_cache`, and kept
-- current by the same reconcile pass (`search::reconcile`); `note_index_state` says when a full
-- pass last finished, so a reader never trusts a half-filled table.
--
-- `meta` is the note's list JSON without its `mtime` (see `note_index::meta`). Who wrote a note
-- is not stored: it depends on the current file hash against `note_provenance`, which changes
-- without the note changing, so it is read per request (`note_marks`).
CREATE TABLE IF NOT EXISTS note_index (
    path TEXT PRIMARY KEY,
    folder TEXT NOT NULL,
    title TEXT NOT NULL,
    mtime INTEGER NOT NULL,
    size INTEGER NOT NULL,
    hash TEXT NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0,
    note_type TEXT,
    status TEXT,
    visibility TEXT,
    decision_needed INTEGER NOT NULL DEFAULT 0,
    -- 0 for a note below one of HQ's own folders (`_archive`, `_attachments`, ...).
    listed INTEGER NOT NULL DEFAULT 1,
    meta TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_note_index_listed_mtime ON note_index(listed, mtime DESC);
CREATE INDEX IF NOT EXISTS idx_note_index_folder ON note_index(folder);

CREATE TABLE IF NOT EXISTS note_index_state (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
