# Nothing asks `hub-state` yet, and nothing writes a goodbye

**Reason skipped:** the bridge serves this phone's battery, charger and goodbye from
`device-power.json` beside `config.yaml` (`hq_bridge::state`, offered to `bridge.followers`), tested
over real loopback endpoints, and the app writes the battery and charger (`PowerWatcher`, only while
the bridge runs). The app writes no goodbye, and no loop asks for the state. Android code is
compiled in CI only.
**Date:** 2026-12-20
**Where:** `crates/hq-bridge/src/state.rs`, `crates/hq-cli/src/commands/bridge.rs`, `apps/android`
**Remove when:** the app writes a goodbye when HQ is stopped on purpose, and the lease loop asks
`hub-state` (slice 7 of `docs/plans/hub-follow-and-failover.md`).
