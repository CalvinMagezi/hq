# Charter rows that have a table and tests but no driver behind them

**Reason skipped:** the charters slice (W5) enforces the gate, helper publish, Stop everything, the expiry sweep and the allowance pace. The rows below need the session driver, the router or the `ask_owner` thread's PR, each a bigger change than this slice.
**Date:** 2026-12-19
**Where:** `crates/hq-core/src/charter.rs` (`Class`), `crates/hq-db/src/charters.rs` (`note_progress`), `crates/hq-web/src/session_driver/`, `crates/hq-tools/src/harness_session/choose.rs`, `crates/hq-core/src/charter/allowance.rs`
**Remove when:** each bullet below is wired, then delete the bullet.

What is enforced today is in `docs/security/CHARTERS.md`. Left out on purpose:

- **Driver rows of 6.1, what is left**: the chain depth cap, the settle pings for a clean helper, the
  next freed task and the no-progress end are now read from the charter (`session_driver/charter.rs`).
  Not read: a follow-up or CI and lane work row, and the no-progress count only moves when a chain
  wake would start a turn (a charter whose chat is quiet for other reasons ends on its time).
- **Grants row**: a sandbox or folder request for a charter folder still shows its card
  (`folder_request.rs`, `sandbox_request`); `Class::Grants` is in the table only.
- **`git_pr` and `git_commit` use the process working folder**, not the chat's session folder, so on
  the phone hub they are not covered by a charter. On a phone the real paths are `host_run`
  (workspace `git add/commit/push hq/...` is covered as a build step) and `github_write` (covered as
  publish). A `gh pr create` shape for charters is not classified.
- **Metered lanes**: `allowance::plan` ranks them last and honours `metered_soft_usd`, but no harness
  lane is classified as metered yet. The rest of the ladder already runs without it: `failover.rs`
  moves a helper whose lane hit a quota before work, `hand_over_failed_lane` (PR 1416) hands a lane
  over after work, and `choose.rs` ranks lighter lanes last for heavy work without refusing them.
  Missing: the owner is not told once when a lane move happened under a charter.
- **Timed wake** covers the pipeline's refill queue (`refill_waits`) only. A chat start that fails
  with `no agent can take` still says so and stops, as before.
- **Merge card as an ask**: on purpose a card with Allow, never a plain ask, because an answer to an
  ask must not approve a call. The brief shows a row when merges wait (PR 1439); repeating the
  nudge is the pulse's outreach ladder.
- **The night ask's send step**: the brief's night question (`brief_asks.rs`) answers with a `send`
  sentence that the web and phone apps do not yet send in the chat, so "Start until 07:00" starts
  nothing until they do. The pre-flight batch (charter `expected` list) is not in that sentence.
