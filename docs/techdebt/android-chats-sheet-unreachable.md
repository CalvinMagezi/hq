# The Android chats sheet, pins and archive code are unreachable but not deleted

**Reason skipped:** the cutover to one main chat (no switcher, no All chats, no New chat) was kept to
what can be reverted in one commit and checked by CI, since the Android build cannot be compiled in the
session that wrote it.
**Date:** 2026-12-02
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/ui/chat/ChatsSheet.kt`, `ChatViewModel.kt` (`openChats`, `pinChat`, `archive`, `undoArchive`, `chatsOpen`, `chatSearch`), `ChatState.kt` (`Pins`), `ChatsSpokenMarkTest.kt`, `ChatBLogicTest.kt`, `ChatSlotTest.kt`
**Remove when:** the cutover has run on a phone for a week with nothing wanting the list back.

Nothing opens `ChatsSheet` any more, so `chatsOpen` is never true. Delete the sheet, the pin and
archive paths, the three tests that drive them, and the `onOpenChats`, `onCloseChats`, `onNewChat`,
`onSearchChats`, `onPinChat`, `onArchive` and `onUndo` actions. The strings `chat_chats`,
`chat_pin`, `chat_unpin` and the archive strings go with them.
