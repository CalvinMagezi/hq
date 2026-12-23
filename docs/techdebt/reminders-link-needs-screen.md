# A reminder's link does not open that reminder

**Reason skipped:** the link was made before either app had a Reminders screen. Both have one now, and neither was changed to jump to the reminder the link names.
**Date:** 2026-11-26
**Where:** `crates/hq-tools/src/reminders/fire.rs` (`build_item`), `apps/hq-web/src/routes/reminders.tsx`, `apps/android/app/src/main/kotlin/example/hq/spike/ui/inbox/InboxScreen.kt`
**Remove when:** `/reminders?id=<id>` shows that reminder on the web, or the link stops carrying an id.

The web opens the Reminders list and reads `?id=` without using it. The phone's Inbox card for a
reminder has Done and Snooze on it, so it is answered in place.
