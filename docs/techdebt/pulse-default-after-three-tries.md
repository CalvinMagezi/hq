# After three unanswered tries HQ goes dormant but does not take its default yet

**Reason skipped:** the brief has HQ take its recommended option when it is fully reversible (R0) and say so on the return card. That needs an ask with a stored `default_after` option, which is the `ask_owner` tool (separate thread). Today the pulse only goes dormant, and the ledger kind `default_taken` is reserved.
**Date:** 2026-12-19
**Where:** `crates/hq-web/src/pulse.rs` (`act`, dormant branch and `return_card`), `crates/hq-db/src/pulse.rs` (`KIND_DEFAULT_TAKEN`)
**Remove when:** `ask_owner` stores a reversible default with each ask and the runner takes it at the third unanswered try.
