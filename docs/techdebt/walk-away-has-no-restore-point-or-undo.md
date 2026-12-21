# Walk-away has no restore point, so it covers no delete, move or copy

**Reason skipped:** the brief records a git checkpoint before every writing step and offers Undo on the end summary. The checkpoint and `hq undo` belong to the trusted-runner slice (WA2, workstream B1), which builds on this one. Without them a covered `rm` could destroy uncommitted work.
**Date:** 2026-12-20
**Where:** `crates/hq-tools/src/host_run/walk_away.rs` (no `rm`, `mv`, `cp`, `git reset --hard`, `git clean`), `crates/hq-tools/src/charter.rs` (`walk_away_summary` lists steps, with no Undo button)
**Remove when:** B1 lands a checkpoint taken before each covered writing command; then add those heads and an Undo line per step to the summary.

The end summary says what ran and what waited. Vault edits and topic moves already have the per-reply Undo.
