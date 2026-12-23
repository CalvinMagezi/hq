# Only one trigger raises the automatic handover

**Reason skipped:** The handover engine and its internal command landed first; wiring the session supervisor to raise a handover for the other causes is a separate step.
**Date:** 2026-12-15
**Where:** `crates/hq-tools/src/harness_session/handover/`, the session supervisor
**Remove when:** The supervisor also calls `supervisor_command` on a declined lane failure and an unreachable host, and writes the heartbeat on every sweep.

`helper_handover` (manual) and `handover::live::supervisor_command` (the internal command
the automatic triggers use) exist and are tested. The session driver calls `supervisor_command` for one
trigger, a helper whose own limits ran out (`hand_stuck_helper_over` in `hq-web/src/session_driver.rs`,
cause `LaneFailure` "stalled"). No sweep yet notices a failed lane that `failover` declined, or a
computer that dropped off, and raises a handover. The
last-clean-look heartbeat (`session_heartbeats`) is only written when a handover reads the checkout
(`Live::inspect`), so a sudden disconnect hands over by itself only if a handover look happened
earlier. Wiring the supervisor to write a heartbeat on every sweep and to call `supervisor_command`
on a stall, a lane failure that `failover` declined (work already done) and a host unreachable past
`DEFAULT_GRACE_SECS` is the next step. Remove this note when it lands.

The one exception is `hq-edge` work parked on `local_build_needed`: the sweep calls
`edge::escalate::promote_waiting` each tick, so a computer that comes back takes it. Nothing yet
sets the flag by itself: the coder or a step has to fail with `escalate::reason(..)`.

Also not covered by a test that touches real git: `Live::wip_commit` (runs `git add -A` and
`git commit --no-verify` in the worktree, this computer only) and `resume_branch` in
`github/edge.rs`.
