# A message steered into a running reply lives only in memory until the reply takes it

**Reason skipped:** saving it at once would put it in the chat before the model has seen it, so the saved order would no longer match what the model read, and a reply that ended first would need its message moved. The window is the rest of one running reply, and a restart of HQ ends that reply too.
**Date:** 2026-12-11
**Where:** `crates/hq-web/src/ws/steer.rs`
**Remove when:** a restart of HQ can resume a reply, or pending steers are kept in the database.

The app's outbox drops its copy when HQ says `steer_accepted`. If HQ restarts before the reply took the message (`steer_applied`), the text is gone with the reply, and the client id it claimed stays claimed, so a resend would be answered as a repeat. The owner sees the waiting line ("HQ has this") disappear when the chat reloads.
