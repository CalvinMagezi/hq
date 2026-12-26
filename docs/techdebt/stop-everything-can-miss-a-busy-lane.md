# Stop everything can miss a test lane that is busy

**Reason skipped:** found while reviewing lanes on the phone; it is how lanes on computers already
behave, and the fix belongs in the lane runner for both.
**Date:** 2026-12-26
**Where:** `crates/hq-host/src/e2e_lanes.rs` (`take`, `open`), `crates/hq-tools/src/e2e/outside.rs`
(`end_all_runs`)

A lane is taken out of the runner's map while it answers a call, and a new one is put in only once it
is ready. `end_all_runs` lists the map, so a lane that is opening or mid-call at that moment lives on
(until 15 idle minutes). The fix is for the runner to remember that everything was stopped and to end
such a lane when it comes back.
