# Modes and screen time have never run on the A32

**Reason skipped:** cloud sessions cannot build Android; the pure rules have JVM tests and the Android parts compile in CI only.
**Date:** 2026-12-18
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/modes/`, `.../usage/`
**Remove when:** each is run on the A32 once: Do Not Disturb, ringer and media volume set and put back; a calendar meeting starting and ending Meeting; Night at the set hours; Stop mid-mode; the Usage access screen opening from Settings and the top apps matching the phone's own Digital Wellbeing; One UI 5.1 honouring `setRingerMode` under Do Not Disturb Priority; `queryAndAggregateUsageStats` totals for a 7 day look.

Known guesses: the order DND then ringer then volume; that Samsung's own "Bedtime mode" is untouched; that daily buckets line up with local midnight.
