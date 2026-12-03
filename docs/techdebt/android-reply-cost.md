# What HQ used on Android does not say what the reply cost

**Reason skipped:** the "This reply" block of the board lists the steps, the time and the cost of one reply. The phone has the steps and their durations (each tool step carries `durationMs`) but no per-reply cost: HQ reports spend by period and by key, not by message, so any figure shown here would be invented.
**Date:** 2026-12-03
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/ui/chat/UsedSheet.kt` (`UsedWords.thisReply`)
**Remove when:** HQ returns a cost with each reply, or with the thread's message list, and the phone can read it.

"This reply" says how many steps HQ took and for how long, and leaves the cost out rather than guess. The "What HQ used" sheet lists the notes read and the web pages opened from the same tool steps the chat already shows, so nothing is fetched for it.
