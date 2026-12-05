# Topic notes are keyed by path, so a note moved outside HQ loses its record

**Reason skipped:** the vault spec preferred a stable note id, but ids live in a note's front matter and are minted only when a link is copied (`/api/note/link`); nothing in the database maps an id to a path. Keying by path with a rewrite on every move HQ itself makes (`topics::notes::note_moved`, `folder_moved`) covers every move the app, the tools and link capture do, and `task_links` already keys by path.
**Date:** 2026-12-05
**Where:** `crates/hq-db/sql/183_topic_notes.sql`, `crates/hq-db/src/topics/notes.rs`, `crates/hq-tools/src/note_index.rs`
**Remove when:** notes carry a stable id the index reads (a `note_id` column in `note_index`), and topics, tasks and provenance all key by it.

A note renamed or moved in a file manager, git or another editor looks to HQ like a delete and a create. Its row in `topic_notes` (an owner's add or removal) stays on the old path, so the note drops out of the topic (and a removal stops holding) until it is added again. Rows of notes that were truly deleted also stay: they are never listed (the list joins `note_index`) but they are not swept either, and the rights erasure path removes them by path. The fix is to index `note_id` and heal paths when a known id turns up at a new path.
