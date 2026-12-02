# Android does not yet offer reply-to, star or off the record

**Reason skipped:** no Android SDK in the session that built the server and web parts, so the phone UI could not be compiled or run there.
**Date:** 2026-12-02
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/data/ChatConnection.kt` (`chatFrame`), `ui/chat/Bubbles.kt`, `ui/chat/Composer.kt`, `ui/chat/ChatState.kt`
**Remove when:** the phone sends `reply_to` and `off_record`, shows the marks, stars through `POST /api/threads/{id}/messages/{mid}/star` and handles `message_starred`.

Nothing leaks meanwhile: an Android edit or regenerate of an off-the-record message stays off the
record on the server (`keep_replaced_marks` in `crates/hq-web/src/ws/mod.rs`), and the Shelf and
search never list such messages.
