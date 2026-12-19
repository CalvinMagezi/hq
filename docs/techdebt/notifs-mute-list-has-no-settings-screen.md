# The notification mute list can only be changed by the launcher, not in the main app's Settings

**Reason skipped:** the plan puts the per-app panel and its long-press menu in the HQ launcher (`apps/android/home/**`, owned by the launcher session), and the main app has no list of installed apps to pick from yet. The provider already takes `call("mute")` and `call("unmute")`.
**Date:** 2026-12-18
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/notifs/NotifMutes.kt`, `apps/android/app/src/main/kotlin/example/hq/spike/ui/settings/NotifListenerRow.kt`
**Remove when:** the launcher panel calls mute and unmute, or the Settings row lists the apps that have posted lately with a switch each.

Until then the owner can mute an app only by the launcher once it calls the provider. The deny list needs no mute: it always wins.
