# Walk-away's server side stays until the phone app has Skip permissions

**Reason skipped:** the phone app is released on its own and still shows walk-away's clock, so the server keeps `/api/walk-away` and the web keeps the strip that ends one.
**Date:** 2026-12-24
**Where:** `crates/hq-web/src/walk_away_api.rs`, `crates/hq-core/src/walk_away.rs`, `apps/hq-web/src/components/chat/WalkAway.tsx`, `apps/hq-web/src/lib/walkAwayApi.ts`
**Remove when:** the owner's phones run an app with the Skip permissions switch.
