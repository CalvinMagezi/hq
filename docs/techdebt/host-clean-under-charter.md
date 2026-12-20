# Cleaning a disk always asks, even for build folders a charter could cover

**Reason skipped:** the brief says HQ cleans on its own (D8, M4 "reversible verbs run under a charter or walk-away with no card") but the owner's rule for this slice is that anything that deletes goes through a card with a dry run first. So `host_clean apply` is in the always-ask class and a charter does not lift it. A build folder that is made again by compiling, with no data, is the safe case a later decision could let a charter or walk-away cover.
**Date:** 2026-12-20
**Where:** `crates/hq-agent/src/governance/tainted_calls.rs` (`always_ask_reason`), `crates/hq-core/src/charter.rs`
**Remove when:** the owner decides whether `target:` ids (never `cache:` ids, which cost data, and never `worktree:` ids) may run under walk-away with a restore note in the end summary.

The cost of leaving it: a low disk at night waits for one tap in the morning, not the walk-away drill's "cleans within one facts cycle".
