# Team context and member leases: the in-process side and the checker are not done

**Reason skipped:** workstream T5 lands the shared folder, scope inheritance, the contract on
`agent_delegate`, member leases, `task_history` and the wikilink index first, because every later
team slice reads them.
**Date:** 2026-12-19
**Where:** `crates/hq-tools/src/a2a/contract.rs`, `crates/hq-tools/src/harness_session/task_notes.rs`
**Remove when:** the items below are built or dropped on purpose.

- `spawn_subagents` (in-process sub-agents) takes no contract fields and no inherited scope yet; only
  `agent_delegate` and a spawn made from inside a session do.
- A reviewer still sees the writer's history. "A checker gets only the contract and the deliverable"
  needs the verifier to start from the sub-task description and the deliverable path.
- `context_ask_hq` (the helper's "ask HQ" call) is neither renamed nor routed to the lead; it is not
  on the helper allowlist, so no helper reaches it.
- The team folder `Notebooks/Teams/<team id>` is derived from the team id, not stored. The
  supervisor sweep now writes `team.md` there for a team that asked to hear once, and a settled team
  gets `rollup.md` (T6, `team-settle-slice-one.md`); other teams get no folder note.
- Wikilinks are indexed for notes under `Notebooks/` only, the same set as the note index. Links
  are matched by file name, so two notes with one name both answer.
- A heartbeat from a launched session refreshes its lease; the stale-lease sweep still ignores
  spawned leases (they follow their session), so a silent but running member shows its last
  heartbeat in `task_history` and is not ended for it.
