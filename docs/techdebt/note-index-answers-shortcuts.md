# Moves and backlinks still list every folder, and a move's mention list skips some properties

**Reason skipped:** a move and a backlink read only the notes the index names, but still list the folders to catch edits the index has not seen. The "still named in text" list after a move now comes from the text index, which holds bodies, titles and tags, so a path written only in another property is not listed.
**Date:** 2026-12-27
**Where:** `crates/hq-vault/src/relink.rs`, `crates/hq-tools/src/vault/linked.rs`, `crates/hq-tools/src/vault_reorg.rs`
**Remove when:** listing folders shows up in real timings, or a missed mention matters.
