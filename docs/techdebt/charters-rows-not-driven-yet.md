# Charter rows that have a table and tests but no driver behind them

**Reason skipped:** the charters slice (W5) enforces the gate, helper publish, Stop everything, the expiry sweep and the allowance pace. The rows below need the session driver, the router or the `ask_owner` thread's PR, each a bigger change than this slice.
**Date:** 2026-12-19
**Where:** `crates/hq-core/src/charter.rs` (`Class`), `crates/hq-db/src/charters.rs` (`note_progress`), `crates/hq-web/src/session_driver/`, `crates/hq-tools/src/harness_session/choose.rs`, `crates/hq-core/src/charter/allowance.rs`
**Remove when:** each bullet below is wired, then delete the bullet.

What is enforced today is in `docs/security/CHARTERS.md`. Left out on purpose:

- **Driver rows of 6.1** (settle pings and chain depth inside a charter, "next freed task", CI and
  lane work): `hq_core::charter::Class` names them and `covers` is tested, but the session driver
  does not ask a charter before its own caps (`session_driver/chain.rs` MAX_CHAIN_DEPTH). Nothing
  calls `charters::note_progress` either, so the no-progress end never fires on its own; the time
  limit, Stop and Stop everything do.
- **Grants row**: a sandbox or folder request for a charter folder still shows its card
  (`folder_request.rs`, `sandbox_request`); `Class::Grants` is in the table only.
- **`git_pr` and `git_commit` use the process working folder**, not the chat's session folder, so on
  the phone hub they are not covered (the file tools, `github_write` and helper publishes are).
- **Metered lanes**: `allowance::plan` ranks them last and honours `metered_soft_usd`, but no harness
  lane is classified as metered yet, so the router never calls it. Re-weighting heavy work and
  handing over a rate-limited helper are in the ladder and not wired into the router.
- **Timed wake** covers the pipeline's refill queue (`refill_waits`) only. A chat start that fails
  with `no agent can take` still says so and stops, as before.
- **Merge card as an ask, the evening overnight ask, the pre-flight batch in the plan ask and the
  stale-park batch** wait for the `ask_owner` thread's PR (the brief's W1/W2); the charter card
  already lists `expected` calls, so one yes can cover them when that lands.
