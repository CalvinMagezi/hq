# The team integration branch is a first slice

**Reason skipped:** workstream T7 (ownership and integration) gives a team one integration branch,
folded into by `report_done` and published once by the lead. It is unit tested against real git
repositories and a scripted host, and has not run with real helpers.
**Date:** 2026-12-19
**Where:** `crates/hq-tools/src/harness_session/team_branch.rs`, `crates/hq-host/src/integrate.rs`
**Remove when:** a real team has finished a feature through it and the points below are settled.

- Only `agent_delegate {integrate: true}` makes a member that folds. `harness_session_spawn` does not.
- The lead's own commits on its branch are not folded; it publishes the team branch, and the lead
  rebases onto it first if it changed files too.
- Each fold is one squashed commit; folding a member again adds a second commit with the same
  subject, so a long-running member leaves several.
- The integration worktree is left in place when the team ends. The T6 settle step should remove it
  and open the pull request without the lead asking.
- `team_roster` does not show the integration branch yet.
- The Mac host needs a build with `worktree.integrate`; until then every fold degrades to "not
  folded" and the work stays on the member's branch.
