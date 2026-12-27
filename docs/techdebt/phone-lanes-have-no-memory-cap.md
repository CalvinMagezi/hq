# Lanes on the phone have no memory cap

**Reason skipped:** the cap is passed on Android since HQ moved to Ekyuma 0.1.12, but no lane has been
seen to start under it on a real phone.
**Date:** 2026-12-26, narrowed 2026-12-27
**Where:** `crates/hq-host/src/e2e_lanes.rs` (`global`)
**Remove when:** a lane was seen to start under the cap on a real phone.

If the phone's system does not apply the limit, a page that grows without end is still left to
Android's low-memory killer.
