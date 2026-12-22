# Restarting a service or stopping a left-over process always asks, even under walk-away

**Reason skipped:** the walk-away brief (M4) says reversible verbs run under a charter or walk-away with no card. This first slice puts every `host_fix` change in the always-ask class, so nothing on a computer changes without a tap. Restarting an HQ service and stopping a left-over process are the safe cases a later decision could let a charter or walk-away cover. A reboot keeps its card either way.
**Date:** 2026-12-22
**Where:** `crates/hq-agent/src/governance/tainted_calls.rs` (`always_ask_reason`), `crates/hq-core/src/charter.rs`
**Remove when:** the owner decides which `host_fix` actions may run under walk-away, with a line in the end summary.

The cost of leaving it: a bridge that dies while the owner is away waits for one tap.
