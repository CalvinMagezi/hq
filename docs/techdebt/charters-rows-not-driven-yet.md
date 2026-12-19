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
- **Metered lanes**: `allowance::plan` ranks them last and honours `metered_soft_usd`, but no harness
  lane is classified as metered yet. The rest of the ladder already runs without it: `failover.rs`
  moves a helper whose lane hit a quota before work, `hand_over_failed_lane` (PR 1416) hands a lane
  over after work, and `choose.rs` ranks lighter lanes last for heavy work without refusing them.
  Missing: the owner is not told once when a lane move happened under a charter.
- **Merge card as an ask**: on purpose a card with Allow, never a plain ask, because an answer to an
  ask must not approve a call. The brief shows a row when merges wait (PR 1439); repeating the
  nudge is the pulse's outreach ladder.
