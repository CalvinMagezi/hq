# The Android Needs-you sheet has two tabs, not the four the board draws

**Reason skipped:** the brief for the new look names Needs you, Activity (with Updates and Done) and the Done contents. The board also draws Tasks and Helpers tabs in the sheet and filter chips (All, Tasks, Helpers, HQ) above the Updates list, which no brief line covers and which would need a new Tasks and Helpers pane inside the sheet.
**Date:** 2026-12-03
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/ui/inbox/ActivityPane.kt`, `apps/android/app/src/main/kotlin/example/hq/spike/ui/inbox/InboxScreen.kt`
**Remove when:** Tasks and Helpers open inside the sheet and the Updates list can be filtered by who did the work.

Tasks and Helpers stay reachable the way they were: from Settings, from links in the chat and from `hq://` links. The strings `inbox_doors_label`, `inbox_door_tasks` and `inbox_door_helpers` are unused until the tabs exist. The Updates list shows every update, newest day first, as before. The unread dot and the count on Activity use the server's `read` flag; an HQ that does not send the flag leaves every update unread, so the count never reads zero by mistake.
