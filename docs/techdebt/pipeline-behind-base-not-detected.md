# A pull request that is only behind its base is not rebased

**Reason skipped:** `pr_merge check` (`hq_core::merge_check`) has no "behind" rule, so a branch that is merely behind a moved default branch but merges cleanly is a normal merge card, and only a real conflict (`Block::Conflict`) reaches the rebase helper.
**Date:** 2026-12-17
**Where:** `crates/hq-core/src/merge_check.rs`, `crates/hq-web/src/session_driver/pipeline/ci_fix.rs` (`rebase`)
**Remove when:** a repository the owner uses requires branches to be up to date before merging and the merge card is refused for it.

The rebase helper is capped at one try per pull request (`rebase:<repo>#<n>`) and only starts for a conflict on a green pull request HQ can trace to its own `hq/*` branch and task.
