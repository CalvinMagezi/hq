# device_apps is unit tested only, on a phone and between two phones

**Reason skipped:** the Kotlin half is compiled and JVM tested in CI only, and no phone has answered a real ask. The bridge half is tested with real iroh endpoints on loopback (`crates/hq-bridge/tests/apps.rs`); two real phones are needed for the rest.
**Date:** 2026-12-21
**Where:** `crates/hq-tools/src/device_apps.rs`, `apps/android/app/src/main/kotlin/example/hq/spike/bridge/DeviceAppsWatch.kt`, `apps/android/app/src/main/kotlin/example/hq/spike/bridge/DeviceAppsRules.kt`, `crates/hq-bridge/src/apps.rs`, `crates/hq-cli/src/commands/bridge_apps.rs`
**Remove when:** on the A32, "which apps did I use today?" lists apps that match Screen time with no bank or wallet among them, "what apps are installed?" matches the launcher, and a refused switch or missing Usage access is named in the answer; and on the Note 10+ after it lists the A32 under the apps switch, "which apps did I use on the Note 10 today?" asked on the A32 lists them within about ten seconds, and the A32 is refused with a plain reason before the switch is on.

Known gaps: the app's list of devices allowed to see its apps starts empty after a restart (the same limit `bridge.followers` has); the `device_apps` row on any outside agent's profile does not exist, so another agent reaches it only through a later change (the card flow is built and tested).
