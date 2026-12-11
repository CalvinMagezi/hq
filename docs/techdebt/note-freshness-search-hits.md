# Search hits get only the name and date reasons

**Reason skipped:** a search hit carries a snippet, not the note, and reading each hit's folder and text for 20 results would make every search slower for a mark HQ sees anyway when it opens the note.
**Date:** 2026-12-08
**Where:** `crates/hq-tools/src/vault/graph.rs` (`VaultSearchTool::execute`), `crates/hq-memory/src/note_freshness.rs`
**Remove when:** search results come from the note index with its folder listing, or measurement shows HQ quotes from snippets without opening notes.

A hit shows a `freshness` mark only for reasons the path, title and file time can give: a model-made insight note, a dated name a month back, a note untouched for four months. Banners, lapsed dates and a newer note of the same series show only when the note is read (`vault_read`, `vault_batch_read`).
