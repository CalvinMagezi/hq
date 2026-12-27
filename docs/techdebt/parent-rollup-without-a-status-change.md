# A parent is only re-read when a sub-task changes status

**Reason skipped:** the roll-up hangs off the one status write path. Archiving, parking, deleting
or moving the last open sub-task, or filing a new one, changes no status.
**Date:** 2026-12-27
**Where:** `crates/hq-db/src/tasks/rollup.rs`
**Remove when:** those writes call the roll-up too.

The parent then stays where it was until the next status change below it. A parent left in
progress this way is still found by the tidy's finished-parent rule once every sub-task is
complete, and a new sub-task takes a parent back out of review as soon as it is started.
A holder that went silent counts as a claim until its lease is closed, so a parent is also left
when the last sub-task finishes in that gap.
