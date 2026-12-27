# The note change list is never trimmed

**Reason skipped:** it grows by one small row a change, so years of use stay in single megabytes.
**Date:** 2026-12-27
**Where:** `crates/hq-db/src/note_changes.rs`
**Remove when:** rows older than a set age are dropped by a daemon task, keeping each reader's place.

`note_changes` and `note_change_readers` only grow. A reader name that is used once keeps its row.
