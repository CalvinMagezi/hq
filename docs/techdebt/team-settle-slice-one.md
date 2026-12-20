# Team settle and roll-up: opt-in only, and a few pieces are not built

**Reason skipped:** workstream T6 lands the settle message, the roll-up note and card, and the close of
finished workers for teams whose lead asks (`report: "when_settled"`). Making it the default belongs to
the evaluation (T12), which has to show a team beats one helper first.
**Date:** 2026-12-19
**Where:** `crates/hq-tools/src/a2a/team_settle.rs`, `crates/hq-tools/src/a2a/team_rollup.rs`, `crates/hq-db/src/teams.rs`
**Remove when:** the items below are built or dropped on purpose.

- The settle message and the held relays exist only for a team that asked. A delegation without
  `report` keeps a relay per finished turn, and `spawn_subagents` (in-process) has no `report` field.
- The roll-up is written by HQ from the workers' own reports, by reference. The lead is told its path
  but nothing makes the lead check the work or add its own section; a second settle overwrites the note.
- A held finished turn is only told through the settle message. If a worker's agent status never reads
  idle or done (a stale status the supervisor does not clear), the team does not settle and the lead
  hears nothing until the worker exits or is stopped. There is no "held for too long" alarm yet.
- Only workers that are direct children of the team's root are held. A nested lead's own workers still
  report to it per turn, and the nested lead's finish is what the root's settle sees.
- The in-process `graph` mode still waits per wave and passes no upstream output
  (`crates/hq-agent/src/agents/modes.rs`): a ready queue and results passed by path are not built.
- The pulse and the Helpers sheet still show a team as separate threads; one work thread per team
  belongs to the team screens (T9).
- Auto-close uses `agent_host.settle_close_minutes` counted from the settle, and closes only workers
  that are running and idle or done. A worker that is stopped keeps its worktree rules as for any stop.
- The reviewer and fixer the pipeline starts, review helpers and stack jobs: only the pipeline
  reviewer joins the builder's team; the others still start outside any team.
