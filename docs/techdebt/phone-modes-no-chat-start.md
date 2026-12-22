# Modes can only be started on the phone, not from chat

**Reason skipped:** a chat tool needs a new `device_actions` wire contract (spec, store, fake and tests in `crates/hq-tools/src/device_actions/`) and an approval class, which is a Rust change this phone-only slice did not carry. The phone starts modes itself (Settings, calendar, night hours), all through `PhoneControl`.
**Date:** 2026-12-18
**Where:** `ModeRunner` in `apps/android/app/src/main/kotlin/example/hq/spike/modes/ModeAndroid.kt`
**Remove when:** a `phone_mode` chat tool exists that sends `mode.set` as a device-action module declaring `rung = Rung.Switches`, and it calls `ModeRunner.choose`.

"Put me in Meeting mode" typed to HQ does nothing today. The module would be a thin `DeviceActionModule` over `ModeRunner.choose`; the gate already handles the rung and the audit.
