# A failover move cut off after its worktree was made can leave that worktree behind

**Reason skipped:** the cut-off window is a few statements wide and the recovery for it needs the checkout record, which is only written once the replacement is up.
**Date:** 2026-12-16
**Where:** `crates/hq-tools/src/harness_session/failover.rs`, `crates/hq-tools/src/harness_session/launch.rs`
**Remove when:** `failover_attempts` also records the worktree the move made, so recovery can adopt or remove it.

If the supervisor sweep is dropped after `spawn_on_as` made a fresh worktree and branch but before
`session_checkouts` recorded them, the retry adopts the replacement session but cannot tell that
checkout apart from none. The worktree and branch stay on disk until the owner removes them.
`failover_attempts` also guards a single process only: two daemons on one vault could still race
(`FlightGuard` is in-process).
