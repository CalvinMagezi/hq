# Starting a walk-away does not approve what already waits

**Reason skipped:** the brief says pending non-floor approvals are approved when walk-away starts. Each parked call needs the covering check run again against its saved arguments and a resume turn started, which is the owner-resume path rather than a charter one. Doing it half way would approve calls the gate would still refuse.
**Date:** 2026-12-20
**Where:** `crates/hq-web/src/walk_away_api.rs` (`begin`), `crates/hq-agent/src/governance/charter_cover.rs`
**Remove when:** `begin` lists the parked calls (`hq_db::parked_calls::list_parked`), runs each through `OwnerApproval::charter_cover` and answers only the covered ones, listing them in the end summary.

Until then a call that waits when walk-away starts stays on its card; new calls under walk-away run without one.
