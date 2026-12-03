# The phone's reminder alarm knows only reminders it read in the last five minutes, and was never tried on a phone

**Reason skipped:** the phone alarm (#797) covers the common case, a reminder the phone already knew of when HQ was down or its checking thread was asleep. The rest needs a push from HQ, or a longer list on the phone, which is a sync design of its own.
**Date:** 2026-12-03
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/ReminderWake.kt`, `apps/android/app/src/main/java/example/hq/spike/Alerts.java`, `crates/hq-cli/src/commands/start/daemon/tasks_periodic/reminders.rs`
**Remove when:** a reminder has been seen to ring on a phone with the screen off, and a reminder set from another place reaches the phone before it is due without waiting for a five minute read.

Since #797 the phone keeps one exact alarm for the next reminder it knows of, read from its own HQ and from the server HQ, and shows the reminder from its own copy when neither HQ answers. What is still open:

- The phone reads the list at most every five minutes (and at once after a change on the phone). A reminder set from the web, Telegram or a chat in the last five minutes is not in the phone's copy, and rings through the ordinary check only.
- Only the next reminder has an alarm. The phone's own notice has no Done or Snooze, because nothing was reachable to receive them; HQ's own ping still follows once it is back.
- Doze and the Samsung and Transsion battery limits were not tried on a phone when #797 merged, so an exact alarm that the maker's settings hold back is unproven either way. Without the exact-alarm permission the alarm is the inexact one and can be late.
- A reminder that HQ rings from the daemon (up to about 30 seconds late) still reaches a phone that has no copy of it only after the next inbox check (about 20 seconds more). `hq reminders doctor` says when reminders are overdue.
