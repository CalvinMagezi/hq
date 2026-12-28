# Task and answer files of `desk_terminal delegate` are never removed

**Reason skipped:** no host method removes a file, and adding one is a change to what the host does.
**Date:** 2026-12-28
**Where:** `crates/hq-tools/src/desk_terminal/delegate.rs`

`delegate` writes `~/.hq/desk-task-<id>.md` and the tool writes `~/.hq/desk-answer-<id>.md` on the
computer. They pile up, a few kilobytes each, and may hold private words. Fix: a host method that
removes these two names, called once `result` has read the answer and for anything older than a week.
