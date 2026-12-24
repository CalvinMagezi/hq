# Watches: no web screen, no location watches, and none tried on a real phone

**Reason skipped:** the first build covers chat and the phone; the web app can list and stop watches through the chat, and
location watches need the location permission, which HQ does not ask for today.
**Date:** 2026-12-24
**Where:** `crates/hq-web/src/watcher_api.rs`, `apps/android/app/src/main/kotlin/example/hq/spike/watches/`

Also open: a mail watch needs a connected computer with `gws` until HQ has its own Google sign-in; the server HQ is polled
every 15 minutes; text and notification matching, the Turn on tap and the SMS observer while the phone sleeps have only unit
tests behind them.
