# Nothing writes `device-power.json` yet

**Reason skipped:** the bridge serves this phone's battery, charger and goodbye from
`device-power.json` beside `config.yaml` (`hq_bridge::state`, offered to `bridge.followers`), tested
over real loopback endpoints. The Android app does not write that file yet: it is phone code,
compiled in CI only.
**Date:** 2026-12-20
**Where:** `crates/hq-bridge/src/state.rs`, `crates/hq-cli/src/commands/bridge.rs`, `apps/android`
**Remove when:** the app writes `{"battery_percent","on_charger","goodbye","at"}` when the battery or
charger changes and a goodbye when HQ is stopped on purpose, and nothing asks `hub-state` while the
lease loop is unwired (slice 7 of `docs/plans/hub-follow-and-failover.md`).
