-- The last few versions of a vault note, with the text each one had, who wrote it and when, so
-- "what did that agent change in this note" is a diff and a bad edit can be put back.
--
-- One row per change of a note's content, newest last (`id` rises). The text is kept only up to
-- 64 KB (`note_versions::MAX_TEXT_BYTES`); a larger version keeps its hash and size, and the
-- row says so with a NULL text. The runtime keeps at most 20 versions of a note and nothing
-- older than 90 days beyond the newest, and 50 MB in all (`note_versions::prune_path`), so the
-- table cannot grow without bound. Who wrote a version comes from the write path that knew,
-- the same source as `note_provenance`; a version no write path described is `unknown`.
-- It is separate from `note_provenance` on purpose: that table decides what HQ trusts, and a
-- version kept only to show a diff must never change that.
CREATE TABLE IF NOT EXISTS note_versions (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    path         TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    actor        TEXT NOT NULL DEFAULT 'unknown',
    source_kind  TEXT NOT NULL DEFAULT 'unknown',
    session_id   TEXT,
    task_id      TEXT,
    trace_id     TEXT,
    at           TEXT NOT NULL,
    size_bytes   INTEGER NOT NULL,
    text         TEXT
);
CREATE INDEX IF NOT EXISTS idx_note_versions_path ON note_versions(path, id DESC);
CREATE INDEX IF NOT EXISTS idx_note_versions_at   ON note_versions(at);
