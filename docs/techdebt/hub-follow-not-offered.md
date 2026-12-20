# The hub-follow service is not offered by any command yet

**Reason skipped:** this slice is the service and its tests with real endpoints. Offering it needs
the config list of followers (`bridge.followers`), the owner's card that names a peer, and the
phone's `hq bridge run` starting `FollowListener` with the web token, none of which a cloud session
can run on a phone.
**Date:** 2026-12-20
**Where:** `crates/hq-bridge/src/follow.rs`, `docs/plans/hub-follow-and-failover.md` (slice 3b)
**Remove when:** `hq bridge run` offers `hub-follow` to the peers in `bridge.followers`, and the
Android app asks for the grant with `follow::fetch_grant` when the owner turns "Show that HQ here" on.

Also open: nothing turns the web token over when a follower is removed.
