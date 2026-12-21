# The phone's own device facts are not checked on the A32

**Reason skipped:** the Android app is compiled in CI only, and a cloud session cannot run it on a phone. The Rust merge and the Kotlin rules are unit tested.
**Date:** 2026-12-21
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/bridge/DeviceFactsWatch.kt`, `DeviceFactsRules.kt`, `crates/hq-tools/src/machines/own_device.rs`
**Remove when:** the checks below have been done on the A32 and matched Settings.
Slice S2 of `docs/plans/host-state-tools.md` is unit tested only: the Kotlin rules (`DeviceFactsRulesTest`) and the Rust merge (`machines/own_device/tests.rs`). `DeviceFactsWatch` (receivers, `PowerManager`, `ConnectivityManager`, `ActivityManager`) is compiled in CI but never run on a phone.

On the A32, with HQ running, ask HQ "how is your battery" and compare with Settings:

- battery percent, charger on or off, charge type (usb or ac), health (good), temperature within a degree or two
- storage free matches Settings > Storage, memory free is plausible, network kind matches (wifi or cellular)
- power saver on: `battery_saver` turns true within about 30 seconds
- `fresh: true` with the screen off still returns a reading under 5 seconds old (if not, the watcher thread is being paused when the screen is off, and `HubService` needs a partial wake lock)
- kill the app's service: the groups the app gave turn `not_reported` after 15 minutes, never keep an old figure

Not built: thermal is only `throttled` on Android 10 and later (below that only the battery temperature).
