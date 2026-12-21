# After one covered command, the rest of a turn asks again

**Reason skipped:** found while building restore points, outside that slice. `host_run` is an untrusted source, so the output of any command that is not a static probe taints the chat. `charter_cover` stops covering walk-away's "beyond" work (scripts, installs, feature-branch pushes, and now deletes, moves and copies) once the chat is tainted, so a second beyond-command in the same turn asks. A gate test reproduces it: a covered `pnpm install`, then a second `pnpm install`, which asks ("the chat read outside text").
**Date:** 2026-12-20
**Where:** `crates/hq-agent/src/governance/governed_tool.rs` (`taint_source_of_run`), `crates/hq-agent/src/governance/charter_cover.rs`
**Remove when:** the owner decides whether the output of a command a walk-away charter itself covered, in the owner's own work folders, may leave the chat clean (the risk: build and test output can print text from a dependency), or whether such output taints softly, as a local look does.

Until then the walk-away drill will stop at the second beyond-command of a turn, whatever its kind.
