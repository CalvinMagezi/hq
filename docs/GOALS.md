---
audience: owner
order: 84
summary: "Say what you want done: HQ plans it, hands out the work, checks it and stops."
updated: 2026-12-29
---

# Goals

The owner says what they are trying to achieve. HQ plans the work, hands it out, re-plans as
results come in, and stops when the goal is met. A goal is worth it when it takes fewer minutes of
the owner's time than doing the same thing task by task.

## Setting one

1. Say "Goal: ..." in the chat.
2. HQ calls `goal_propose` with `stage: interview`, looks in the vault, tasks and repositories
   first, and asks only what it could not find: at most 6 questions on at most 2 cards (HQ refuses a
   third).
3. HQ proposes the goal. You get one card: the goal, how HQ knows it is met, what it may and may not
   touch, the first tasks, what only you can do, and what one yes allows.
4. Tap Start. Nothing starts before that.

A goal needs someone who benefits, 1 to 5 done lines that can be checked, and an end date.

## What holds it in place

| Guard | Where |
|-------|-------|
| Only HQ files tasks in a goal. Anyone else posts instead | `hq_db::goals::refuse_filing` |
| Every goal task names the done line it moves and has a fixed key, so nothing is filed twice | `hq_tools::goals::file` |
| A step is not claimable until the one before it passes | `hq_db::goals::claim_refusal` |
| A change or stop raises the goal's version: older claims cannot save | `hq_db::goals::write_refusal` |
| A card made for an older version cannot start or widen anything | `hq_tools::goals::answers` |
| Nothing a model calls starts, widens or reopens a goal | only the owner's taps do |

HQ still asks before merging, pushing a main branch, spending, sending anything in your name,
deleting outside a worktree, using credentials or changing its own settings. A goal changes none
of that.

## The loop

The server walks running goals from its driver tick, one pass at a time. A pass reads the database,
so a goal where nothing happened costs no model call.

1. **Takes in posts.** A finding that names a counted thing (a person, a pull request) becomes that
   item's task, done by whoever posted it. The same key never makes a second task, and a count never
   holds more items than it asks for; the rest are set aside.
2. **Checks what was handed in.** The evidence has to exist (a link that answers, a file that is
   there). Then a model that did none of the work judges it from what HQ fetched. No reviewer, no
   pass.
3. **Measures the done lines.** Counts are database counts, commands are run, and files a command
   check depends on were fingerprinted at Start: a changed file fails the line. A check HQ cannot run
   twice pauses that line and says so.
4. **Stops when met.** Free steps are withdrawn, helpers are stopped, the charter ends and you get
   one card with the proof.
5. **Plans, only when something changed.** At most 5 new steps. A step outside the scope asks you to
   widen it and does not run. Three rounds that move nothing stop new steps and ask once.
6. **Hands out** free steps to helpers, up to the goal's number at once.

After the first three results HQ asks "More like these, or change something?", and no sixth item of
a list starts until you answer. After your answer it gives the checker one deliberately wrong item
once; if that passes, the goal pauses. Check-in dates hold new steps until you say carry on, the end
date pauses the goal, and Stop everything pauses every goal.
