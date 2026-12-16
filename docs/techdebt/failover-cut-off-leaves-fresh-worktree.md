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

A retry no longer starts a second replacement beside a launch still in its window: before it
spawns, it lists the host for any live agent `hs-<lane>-<nonce>` on any lane and waits (the attempt
stays `started`) if it finds one, or cannot tell. That check, like `in_flight`, is per host and per
process: two daemons on one vault can still race, and a launch whose pane never gets a row is
reported to the owner only after the move's fifteen minutes.
