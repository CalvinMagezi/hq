# The hub-follow offer has no owner card and no phone side

**Reason skipped:** `hq bridge run` and `hq bridge serve` now offer `hub-follow` to the ids in
`bridge.followers` (with a web token set), but nothing writes that list: the owner has to edit it,
and the Android app does not ask for the grant or open the forward. Those are phone code, compiled
in CI only.
**Date:** 2026-12-20
**Where:** `crates/hq-cli/src/commands/bridge.rs` (`offer_follow`), `crates/hq-bridge/src/follow.rs`
**Remove when:** an owner card names a peer (writes `bridge.followers` through the checked config
write) and the Android app calls `follow::fetch_grant` and opens a `web` forward when the owner turns
"Show that HQ here" on (`docs/plans/hub-follow-and-failover.md`, slice 4).

Also open: nothing turns the web token over when a follower is removed.
