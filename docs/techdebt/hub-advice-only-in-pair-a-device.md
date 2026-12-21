# The advice to move HQ shows only in Pair a device

**Reason skipped:** the follower's watch (`crates/hq-cli/src/commands/bridge_watch.rs`) tells the app
when the hub is low, said goodbye or has been silent for 3 minutes, and the app shows that line
under the hub's row in Pair a device, next to the two buttons that act on it. There is no
notification and no banner on the shown HQ itself, and the watch runs only while the bridge runs
(a phone in deep sleep asks nothing). The notice channel and what a tap opens are the app's
notification code, which cannot be built or tried here.
**Date:** 2026-12-21
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/ui/pairing/PairingScreen.kt`, `bridge/BridgeState.kt`
**Remove when:** the advice also posts a notice on the `needs` channel that opens Pair a device, or
a banner on the shown HQ.
