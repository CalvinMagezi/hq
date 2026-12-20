# A machine under its disk target still gets helpers started on it

**Reason skipped:** the placement score (walk-away brief M3, workstream B3) is a separate slice that depends on the machine registry and picks where every start goes. This slice only reads the disk and gives it back on the owner's word.
**Date:** 2026-12-20
**Where:** `crates/hq-tools/src/harness_session/choose.rs`, `crates/hq-tools/src/harness_session/admit.rs`
**Remove when:** B3 filters a start by `MachineFacts::breaches` (free disk above the job's need) and queues one that fits nowhere.

The disk drill in the brief ("no helper starts there until it is back above target") is not met until then. `machines::any_breach` and the stored breaches are the input B3 needs.
