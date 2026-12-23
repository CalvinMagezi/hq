# The shared helper gate counts and waits, but does not yet ramp starts or queue direct spawns

**Reason skipped:** slice one of workstream T4 (team record and admission gate) lands the ceiling,
the team table and the delegation lane check first, so the later team slices can build on it.
**Date:** 2026-12-19
**Where:** `crates/hq-tools/src/harness_session/admit.rs`, `crates/hq-tools/src/harness_session/launch.rs`
**Remove when:** starts are spread over a minute by pacing and a refused direct spawn is queued.

What is left, in the order it matters:

- A start past `agent_host.max_live_helpers` fails with a wait message. The pipeline's refill queue
  (`choose::is_lane_wait`) retries it and in-process sub-agents wait in line, but a direct chat or
  MCP spawn outside a charter is only told to try again. A queue for those needs a stored request.
- Starts are not ramped: 20 starts made together all launch at once. Pacing by lane headroom and the
  15 percent owner reserve is only applied to the lane choice, not to the timing.
- The charter's `helpers_at_once` is enforced in the spawn tool (`charter_pacing::helpers_full`, the start is queued), not in `admit`, so in-process sub-agents are not held to it.
- `team_id` is set on a session when its parent delegates or a client joins its team, and on an
  in-process run when its task belongs to a team. The pipeline's reviewer and fixer, review helpers
  and stack jobs start outside any team, so they count toward the ceiling but have no `team_id`.
- `tree_root` is still a per-call walk; the limits and the roster do not read `team_id` yet.
- Idle sessions (`last_agent_status` idle or done) cost no slot, as for the other live caps.
