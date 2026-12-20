# Showing another phone's HQ has no screens yet

**Reason skipped:** the hub offers its sign-in to `bridge.followers`, and `hq bridge run` has the
commands `follow_allow`, `follow_request` and `follow_stop` (`docs/HQ_MOBILE.md`), all tested. The
Android app does not send them or show anything: the pairing row, the follow file and the web view's
origin are phone code, compiled in CI only.
**Date:** 2026-12-20
**Where:** `crates/hq-cli/src/commands/bridge_follow.rs`, `apps/android`
**Remove when:** the app has a "Show that HQ here" row on a paired phone that sends `follow_allow` on
the hub and `follow_request` on the follower, and `WebHost` loads `http://127.0.0.1:<port>` with the
given token while following (`docs/plans/hub-follow-and-failover.md`, slice 4).

Also open: nothing turns the web token over when a follower is removed.
