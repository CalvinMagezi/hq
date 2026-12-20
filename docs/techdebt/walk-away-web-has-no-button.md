# Walk-away has a phone button and no web button

**Reason skipped:** the phone is where you leave from, and the routes are the same for any client, so the web banner added no walk-away safety. It was left out to keep the first change small.
**Date:** 2026-12-20
**Where:** `crates/hq-web/src/walk_away_api.rs` (the routes), `apps/android/app/src/main/kotlin/example/hq/spike/ui/walkaway/` (the only client); `apps/hq-web` has none.
**Remove when:** the owner starts walking away from the desk: add a banner and a sheet on the web chat head that call `GET/POST /api/walk-away`, `/extend` and `/stop`.

On a desk the owner asks HQ in chat or uses the phone.
