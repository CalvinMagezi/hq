# A note's answer card shows one question, from the messages the open chat has loaded

**Reason skipped:** the board shows one reply card under a note, so the page shows the latest question asked from that note and its answer. The card is read from the open chat's messages, where the question is a normal message whose first line is the note's path (the web writes the same). It survives closing the notes and restarting the app, but it can only see messages the phone has loaded: a question asked in another chat, or older than the page of history the chat opened with, shows no card until that chat is scrolled back to it.
**Date:** 2026-12-03
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/ui/chat/NoteAsk.kt`, `apps/android/app/src/main/kotlin/example/hq/spike/ShellActivity.kt`
**Remove when:** the notes page asks HQ for the messages that name a note, so earlier questions and chats other than the open one can be listed under it.

The card has no close button. It stays until a newer question about the same note replaces it. If a question never left the phone the card says so and "Open in chat" goes to the message with its Try again.
