# A failing CI after an approved review always counts as a missed defect

**Reason skipped:** the pull request watch (`pr_watches`) reads one state per pull request, `failed`,
with no split between a real code, lint or test error and a flaky or infrastructure failure, and the
CI-failure state machine that would tell them apart is another slice (the audit's Fix 3).
**Date:** 2026-12-17
**Where:** `crates/hq-db/src/review_outcomes.rs` (`settle`, `ci_of`)
**Remove when:** the watch records why a pull request failed, so `settle` can skip an infrastructure
failure instead of scoring the reviewer -1 for it.

The damage is bounded: a lane needs three outcomes for a stack before its score leaves 0, the score
is smoothed toward 0 and capped at -20, and outcomes older than 90 days no longer count. Reviews are
also settled on the first CI result read, so a pull request that fails once and is fixed still
counts as failed.
