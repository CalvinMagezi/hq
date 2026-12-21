# Undo has no button on the walk-away summary, the web or the phone

**Reason skipped:** the server side is done (`host_undo`, the record in `restore_points`, the lines in the end summary). A button needs an owner-only route that puts back a point without a chat card (the owner pressed it), and an Android and web view of the list. Android is compiled only in CI and its merge waits on the owner's decision card, so the chat path ships first.
**Date:** 2026-12-20
**Where:** `crates/hq-tools/src/host_undo.rs`, `crates/hq-web/src/walk_away_api.rs`, `apps/hq-web`, `apps/android` (`ui/walkaway/`)
**Remove when:** `POST /api/restore/undo` (owner-only, in the reachability tests, taking a point id and calling `host_undo::undo` with its own approval) exists, and the walk-away summary shows an Undo per line on the web and the phone.

Until then the summary says "Tell HQ in the chat to undo one, with its id", and the chat shows one card.
