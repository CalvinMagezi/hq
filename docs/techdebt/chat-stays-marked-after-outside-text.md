# A long chat stays marked after it reads outside text once

**Reason skipped:** ending the mark changes when HQ asks, so it is the owner's call.
**Date:** 2026-12-27
**Where:** `crates/hq-agent/src/governance/taint.rs` (`mark_inherited`), `crates/hq-web/src/ws/record.rs`

A turn that only inherited the mark stamps its reply too, so in one long chat there is always a
marked reply in view and HQ keeps asking as if it had just read a web page. The "I checked this"
button was the only thing that broke the chain, and it has been removed. One fix: stamp a reply only
for what its own turn read (`TaintTracker::is_fresh`), so the mark ends once that reply leaves the
model's view.
