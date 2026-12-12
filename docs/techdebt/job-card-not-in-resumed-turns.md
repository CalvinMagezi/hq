# A job card is never made in a turn nobody typed, and a resumed turn does not inherit one

**Reason skipped:** W1 (a resumed turn that carries on with the whole job) is not built. `job_card start` is refused to unattended turns, and a card is keyed by the chat session, so a later resumed turn of the same chat sees it only when it runs in that session.
**Date:** 2026-12-12
**Where:** `crates/hq-agent/src/governance/tainted_calls.rs` (`job_card_refusal`)
**Remove when:** W1 lands and defines the resumed-by-answer turn; add an injection case for it.
