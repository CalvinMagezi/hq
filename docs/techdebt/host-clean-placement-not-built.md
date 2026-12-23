# A computer short of disk can still get a helper when placement has no say

**Reason skipped:** placement (walk-away brief M3) picks a computer only for a start that names none and only when two or more computers are set up. A check for every other start belongs in the start path and was not part of the disk slice.
**Date:** 2026-12-20
**Where:** `crates/hq-tools/src/harness_session/placement.rs`, `crates/hq-tools/src/harness_session/placement_apply.rs`, `crates/hq-tools/src/harness_session/admit.rs`
**Remove when:** a start that names its computer, or runs on the only one, is refused or queued when that computer is short of disk.

Where placement does choose, a computer with less free disk than `agent_host.placement.min_free_gib`
(doubled for heavy work) is passed over, and a start that fits nowhere waits. That figure is the
work's need, not the computer's disk target in `machines`, so a computer under its target but above
the need still takes work.
