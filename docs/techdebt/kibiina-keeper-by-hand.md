# A Kibiina circle started from HQ has no keeper until the owner sets one up by hand

**Reason skipped:** a keeper is a long-running server, and starting one from HQ needs a service on the computer, which is its own change.
**Date:** 2026-12-30
**Where:** `crates/hq-tools/src/kibiina_circle/mod.rs`
**Remove when:** `kibiina_circle` can start a keeper on a chosen computer and link the circle's admin to it.

Until then `add` on a circle with no keeper or shared folder lets the computer in, says on the card
that nothing is copied to it, and copies nothing.
