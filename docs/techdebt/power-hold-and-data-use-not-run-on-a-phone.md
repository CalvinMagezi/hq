# The power hold and data use figures are not proven on a phone

**Date:** 2026-12-22
**Where:** `apps/android/.../bridge/DeviceDataUse.kt`, `crates/hq-web/src/session_driver/slots.rs`
**Reason skipped:** no phone in the build environment.

Check on the A32: after an hour on mobile data, `device_state { groups: ["data"] }` is close to
Settings, Apps, HQ, Mobile data (the periods differ: Android's page uses the billing cycle). Unplug
below 20% with tasks queued under a job card: nothing new starts, one line says why, and the queue
moves again within 30 minutes of charging.

Also left out on purpose: starts made by an outside agent or a chat are not held, only the queue;
data use is not split by helper or by caller.
