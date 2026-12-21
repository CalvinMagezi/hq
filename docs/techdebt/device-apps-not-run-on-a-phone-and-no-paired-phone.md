# device_apps is unit tested only, and another phone's apps are not built

**Reason skipped:** the Kotlin half is compiled and JVM tested in CI only, and no phone has answered a real ask. Asking a paired phone for its apps needs a second bridge service and a second allow list, which is the next slice; until then the tool answers `not_built_yet` for it.
**Date:** 2026-12-21
**Where:** `crates/hq-tools/src/device_apps.rs`, `apps/android/app/src/main/kotlin/example/hq/spike/bridge/DeviceAppsWatch.kt`, `apps/android/app/src/main/kotlin/example/hq/spike/bridge/DeviceAppsRules.kt`
**Remove when:** on the A32, "which apps did I use today?" lists apps that match Screen time with no bank or wallet among them, "what apps are installed?" matches the launcher, and a refused switch or missing Usage access is named in the answer; and the paired-phone half is built.

Known gaps: the `device_apps` row on any outside agent's profile does not exist, so another agent reaches it only through a later change (the card flow is built and tested).
