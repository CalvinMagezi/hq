# Charter rows that have a table and tests but no driver behind them

**Reason skipped:** the charters slice (W5) enforces the gate, helper publish, Stop everything, the expiry sweep and the allowance pace. The rows below need the session driver, the router or the `ask_owner` thread's PR, each a bigger change than this slice.
**Date:** 2026-12-19
**Where:** `crates/hq-tools/src/harness_session/metered.rs`, `crates/hq-core/src/charter/allowance.rs`, `crates/hq-web/src/session_driver/charter.rs`
**Remove when:** each bullet below is wired, then delete the bullet.

What is enforced today is in `docs/security/CHARTERS.md`. Left out on purpose:

- **Metered spend line**: a lane paid by the call is now classified (`harness_profiles.<n>.metered`,
  else a non-empty `*_API_KEY` in the profile `env`) and ranked behind every plan lane
  (`harness_session/metered.rs`, `choose::pick_with`), but nothing totals what metered lanes cost,
  so a charter's `metered_soft_usd` is stored and shown and does not yet take a lane out of the
  order. Needs a per-call cost reading per metered lane.
- **No-progress count while the chat is quiet**: the count moves only when a chain wake or a pulse
  continue turn would start a turn, so a charter whose chat is quiet for other reasons ends on its
  time.
- **Merge card as an ask**: on purpose a card with Allow, never a plain ask, because an answer to an
  ask must not approve a call. The brief shows a row when merges wait (PR 1439); repeating the
  nudge is the pulse's outreach ladder.
