# Voice on a device that shows another device's HQ still talks to its own

**Reason skipped:** the voice sheet keeps a chat link, an outbox and a hand-over of unfinished replies for one HQ only, so pointing it at a second one is a change of its own. The live talk screen was being changed at the same time.
**Date:** 2026-12-30
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/voice/VoiceSession.kt`, `apps/android/app/src/main/kotlin/example/hq/spike/voice/VoiceHandoff.kt`, `apps/android/app/src/main/kotlin/example/hq/spike/talk/TalkActivity.kt`
**Remove when:** hold-home and Talk on such a device ask the HQ on the screen.

Sharing and notifications go to the shown HQ (`ShownHq`, `share/FollowedShare.kt`). Voice does not: a
question spoken on a tablet that shows the phone's HQ is asked of the tablet's own, and the answer is
not in the chat on the screen.

The voice sheet needs:

- A chat link on the shown HQ (`ChatConnection` over `ShownHq.link()`), with a way to close it. It has
  none today and listens to the app lock for as long as the process lives.
- Its client, its `status` and no `MainChat` cache (that id is this device's own).
- An outbox for the shown HQ, or no queuing: a question that cannot be sent should say so and keep
  its words. `VoiceHandoff` then has to watch the reply on the same link.
- Local notes, tasks and reminders (`LocalVerbs`) saved for the shown HQ, which the capture outbox can
  already do.

Talk is smaller: the screen is driven by the server over one socket, so it mostly needs the shown HQ's
client wherever it takes `HqServices.client`, including forgetting a talk.
