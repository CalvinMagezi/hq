# Lanes on the phone have no memory cap

**Reason skipped:** the pinned Ekyuma release refuses `--max-memory-mb` on Android, and the change that
accepts it there is not released.
**Date:** 2026-12-26
**Where:** `crates/hq-host/src/e2e_lanes.rs` (`global`)
**Remove when:** HQ is on the first Ekyuma release after 0.1.11, Android is in the condition that adds
the flag, and a lane was seen to start under the cap on a real phone.

Until then a page that grows without end is left to Android's low-memory killer.
