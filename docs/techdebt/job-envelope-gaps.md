# Job envelopes: what is not covered yet

**Reason skipped:** the first slices cover spawn, publish, sandbox grants, the dollar cap, pause and the brief. These were left out on purpose.
**Date:** 2026-12-15
**Where:** `crates/hq-core/src/envelope.rs`, `crates/hq-tools/src/harness_session/envelope.rs`
**Remove when:** each item below is built or decided.

- A secret read through `host_run` or the chat tools is not yet routed through `Action::ReadSecret`, so only sandbox requests can halt a helper.
- An owner-started session has no implicit envelope. That needs the owner's yes (open decisions 1 and 2 in the architecture note).
- No Pause button on the Android app.
- An envelope does not carry merge-on-green. That is a setting of its own (`agent_host.publish.merge.on_green`, empty by default).
