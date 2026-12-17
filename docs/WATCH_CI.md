---
audience: owner
order: 85
summary: "Ask HQ to watch the CI of pull requests: it answers at once and pings you when they are green, fail or time out."
updated: 2026-12-17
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

## When a pull request is green

A watch that ends green for a pull request in the chat that made it does one more thing, with no
model asked: HQ reads the pull request the way "merge it" would (open, not a draft, mergeable, no
merge commits, every check passed) and puts **the merge card** in Needs you within about 15
seconds, for exactly the commit it read, with one line in the chat saying so. HQ never merges on
its own: the card is yours to allow or dismiss, and allowing it is what merges.

If it cannot make a card you get one plain line saying why (a draft, a merge conflict, a branch
HQ may not merge from, a repository you told HQ never to merge in, or no computer to read it
through). A pull request merged or closed in the meantime gets nothing. If CI turned out not to be
green after all, HQ watches it again, twice at most for that commit, and then says so.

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
always pushed like a reminder. A green wake is answered in `crates/hq-web/src/pr_watch_wake/green.rs`:
`hq_tools::pr_merge::read_for_card` reads, `OwnerApproval::raise_parked` raises the card and parks
it (so the owner's Allow starts the usual resume turn that makes the merge call), and a card that
already waits for the same pull request and commit is never made twice.
