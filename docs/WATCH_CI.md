---
audience: owner
order: 85
summary: "Ask HQ to watch the CI of pull requests: it answers at once and pings you when they are green, fail or time out."
updated: 2026-12-10
---

# Watching CI

Say "watch CI and ping me when green" (or tap the suggestion that offers it) and HQ registers the
watch and answers in one line. The chat is free again straight away: you can ask for anything else
while it waits.

## What happens

- HQ reads the checks of each pull request every two minutes, through the computer that has your
  GitHub login. No model is asked while it waits, so a watch costs nothing but those reads.
- When every pull request has finished you get **one line in the chat and a notification**:
  green, or which ones did not pass.
- If one fails while others are still running, you hear about it at once, once. The watch keeps
  going for the rest.
- A merged pull request counts as done. A closed one counts as not passing.
- After 3 hours (you can say a different time, up to 24 hours) the watch stops and says what was
  still running. If the computer cannot be read for 30 minutes it stops and says that instead.
- Up to ten watches run at once. They are kept in the database, so an app restart loses none.
- "Cancel the CI watch" stops one, or "cancel all the watches" stops every one. "What am I
  watching?" lists them.

The line in the chat and the notification name the repository and the pull request numbers and what
happened. They never carry a pull request title or text a check printed; ask HQ and it reads the
failing checks for you.

## For anything that is not CI

- A time: "remind me at 4" (a reminder, no model).
- A schedule: a [routine](ROUTINES.md) asks the model at the times you pick.
- Telegram and Discord keep `/watch`, which re-runs a prompt on an interval.

## For developers

The tool is `pr_watch` in `crates/hq-tools/src/pr_watch.rs`, rows live in `pr_watches`
(`crates/hq-db/src/pr_watches.rs`), and `hq_tools::pr_watch::sweep` runs on the daemon's
session-supervisor tick (`tasks_periodic/pr_watch.rs`). The notification source is `pr_watch`,
always pushed like a reminder.
