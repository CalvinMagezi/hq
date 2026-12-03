# The answer card under a note lives in memory, for one question

**Reason skipped:** the board shows the reply card under a note after Ask HQ. The phone keeps only the last question asked from a note page, finds its answer in the open thread, and drops the card when the notes close or the app restarts. Keeping every question asked from a note, with its answer, would need HQ to link a message to the note it was asked from, and it has no such field.
**Date:** 2026-12-03
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/ui/chat/NoteAsk.kt`, `apps/android/app/src/main/kotlin/example/hq/spike/ui/chat/ChatViewModel.kt` (`askAboutNote`), `apps/android/app/src/main/kotlin/example/hq/spike/ShellActivity.kt`
**Remove when:** a message carries the path of the note it was asked from, so a note can show its earlier questions.

The question itself is a normal chat message with the note attached, so it and its answer are always in the thread, and "Open in chat" goes there. If HQ cannot be reached while the phone has internet, the message is not sent and the card keeps saying HQ is answering until the notes are closed.
