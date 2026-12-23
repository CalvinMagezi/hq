# A helper that never started is not retried on another lane

**Reason skipped:** retrying means starting a helper unasked, which spends quota and needs the
failover rules to cover a helper that never ran. The queue tidy only returns the task to `to_do`.
**Date:** 2026-12-22
**Where:** `crates/hq-tools/src/harness_session/mission.rs`, `crates/hq-db/src/tasks/tidy.rs`

The task backlog triage (D5) asks for one retry on another lane first, then `to_do`.
