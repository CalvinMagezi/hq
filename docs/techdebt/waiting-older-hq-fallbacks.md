# The phone still works out what waits for itself when an older HQ does not say

**Reason skipped:** a phone signed in to another computer's HQ can be newer than that HQ, and dropping the old rules would leave its cards with no Allow and no kind until the computer updates.
**Date:** 2026-12-22
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/ui/inbox/InboxWords.kt`, `apps/android/app/src/main/kotlin/example/hq/spike/AlertPoster.kt`
**Remove when:** every HQ the phone signs in to sends `waiting` on its items.

The server's word is `crates/hq-web/src/waiting.rs`. The phone takes the closed card's Allow and the
quoted message from it, and keeps its earlier title and action matching only for items without it.
