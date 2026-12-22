# The phone says goodbye only when its battery is nearly flat

**Reason skipped:** the bridge serves this phone's battery, charger and goodbye from
`device-power.json` beside `config.yaml` (`hq_bridge::state`, offered to `bridge.followers`), tested
over real loopback endpoints, and the app writes the battery and charger (`PowerWatcher`, only while
the bridge runs). The follower's watch (`bridge_watch.rs`) asks `hub-state` every 20 seconds. The app writes a goodbye only when its battery is nearly flat, not when HQ is stopped on purpose or the phone is shut down from the menu (Android gives no reliable word before that). Android code is
compiled in CI only.
**Date:** 2026-12-20
**Where:** `crates/hq-bridge/src/state.rs`, `crates/hq-cli/src/commands/bridge.rs`, `apps/android`
**Remove when:** the app also writes a goodbye on a planned stop, if a way to know is found.
