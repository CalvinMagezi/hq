---
audience: owner
order: 83
summary: "One morning message in the chat, or three short cards a day."
updated: 2026-12-24
---

# Daily briefs

HQ speaks first at three moments: when work you walked away from is done, when it is truly blocked, and
once a day in the morning. The first two are in `docs/WEB_PUSH.md` ("The three moments"). This page is
about the third, and about the three daily cards it replaced.

## The morning message

One ordinary message in your chat: at most three things that matter, what HQ would do first, and
buttons that answer it. It scrolls away like any reply. What it offers to do first can start right then:
work that needs a computer that is off is said to wait for it, and gets no button.

- **When.** At `briefs.morning` (07:30 unless you chose another time), whether or not you are in the app.
  It waits for a reply that is being written and for a walk-away to end, and it is skipped when it would be more than three hours late.
- **Whether.** The same rules as the morning card below: an empty day, an unchanged day and three
  mornings nobody read are all silent. It counts as read once HQ sees any sign of you after it.
- **Cost.** One short turn of your usual model. The model is given task ids and counts and reads the
  rest through its tools, so the card's own rows still never leave the device. When no lane has room, or
  that turn is lost, HQ says the counts in fixed words and calls no model.
- **Skill changes.** One line counts the skill changes that wait for your say, when there are any. They
  stay unused until you answer them in the Inbox.
- **Overnight.** What finished in quiet hours, or in the small hours before it, goes in it and is not a
  message of its own.

`briefs.style` is `message` (the default) or `cards`. The Briefs card in Settings changes it. With
`cards`, everything below applies, and the pulse repeats an unanswered question as it used to.

## The three daily cards

Three short cards a day: a morning look at what can be done today, a midday look at what moved, and an
evening look back with up to three things a helper could take overnight. Design and the reasons for
each choice: `docs/architecture/daily-briefs-2026-12-18.md`.

## What it costs

Nothing in tokens. The cards are assembled in Rust from the device's own tables (tasks, helpers,
topics, checks, lane allowance) and stored as JSON. No model is called and nothing leaves the device:
the source `brief` is in `DEVICE_ONLY_SOURCES`, so it is never web-pushed, and task titles from
outside text are counted but never named. `hq usage briefs` shows shown, opened, held back by rule, and
the model-call count (always 0).

## When it speaks

A daemon task (`briefs`) wakes every five minutes and reads the clock. A slot is due from its time
until 180 minutes later in the owner's time zone (`owner.timezone`); a slot missed by more than that is
skipped without a record. Defaults are 07:30, 12:30 and 18:30. Each slot builds once a day.

A brief is held, and nothing is shown, when:

| Rule | Meaning |
|------|---------|
| `empty` | Nothing to say (a new install, an empty vault) |
| `nothing_new` | Midday found nothing new since the morning |
| `no_change_since_last` | The same facts as the last brief within 20 hours |
| `snoozed` | The owner pressed Skip today |
| `back_off` | Three earlier briefs were left unopened: back to a morning probe after 14 days |
| `off`, `late`, `cap` | Slot off, window missed, or the day's cap reached (not recorded) |

Every hit except those last three writes a `withheld` row to the nudge ledger with the rule name.

## What buzzes and what does not

The cards never buzz. The one exception is the morning brief: when it holds a decision (a request, a
task waiting on you or in review, a helper ready to check) or a failure (a helper that failed, a
computer that stopped answering), HQ raises one more inbox item, `brief_notice`, whose whole title is
the counts: "Morning: 2 decisions, 1 helper failed". That item is pushed once a day, held through
quiet hours, and the owner can silence it with the Tips topic. It names no task and carries no text
from the brief. Midday and evening never buzz, whatever they hold. A morning that only has something due,
an offer to start, or news, stays a card.

## Midday only for something that needs you

Midday builds only when something new since the last brief today is a decision for you or a failure
(a new request, a task waiting, a helper ready to check or failed, a computer that stopped, a check
that failed or timed out). A finished task or a check that passed is news for the evening card, so on
its own it holds with `nothing_new`.

## Still waiting

The baseline for what is new is the last brief you opened or answered, not the last one built. When
earlier briefs were never opened, a request, a waiting task, a due task or a stuck line that is still
true comes back with "Still waiting:" in front, so an unread card is carried, not repeated as new. News
(finished tasks, settled checks, helpers that finished) is never marked: an event does not wait.

## Allowance and cleanup rows

- **Allowance row** (morning and evening, never the reason for a brief): each lane's busiest window from
  the stored readings, busiest first, up to three: "Codex 97% of week, ahead of pace, resets Mon; Claude
  42% of week, on pace". The reset day is in your time zone and is named only for a lane that is ahead
  of pace or past the warn line. A lane HQ cannot read is left out, never shown as empty.
- **Cleanup row** (morning, "Stuck"): "9 tasks sat in progress with nobody on them, the oldest 82 days",
  with a **Park all** button, when three or more in-progress tasks have had no lease, write, comment or
  heartbeat for 14 days and have no open sub-task. Park all puts them back to `to_do` (a checkpoint
  stays on the task, so a helper that resumes it starts from there), recorded as `hq-brief-park`. The row
  names no task and goes away once the tasks are moved. `POST /api/briefs/{id}/row-act` with
  `{"act":"park_stale"}` does it; the brief must carry that row.

## What HQ will do next, and merges waiting

While a charter is in force (`docs/security/CHARTERS.md`) the morning and evening cards add to "Next steps":
one line, "Charter until 07:00: <the goal you approved>", and up to two lines "HQ will start WK-3 <title> by
itself", for the tasks in the charter's scope that are ready and that the charter lets HQ start. Each row
opens its task. A task whose title came from outside text is never named. These rows never make a brief on
their own. When pull requests are green and wait for your Merge, the Allowance group says so in one row
("2 pull requests are green and wait for your Merge") that opens the inbox. HQ does not merge these: that tap is yours, unless you listed the repository for merge on green (`docs/security/PUBLISH.md`), which covers only its own reviewed pull requests.

## How much HQ asked

The morning card carries one row in the Allowance group when something asked you or pinged you in the
past 24 hours: "HQ asked you 14 things in the past day. 3 notices came while you were away". The rates
behind it are in `hq approvals census`. It is a count read from the device (`hq_db::approvals_census::load`), never the reason a
brief is made, and a quiet day has no row. What an ask, a helper-hour, an away-hour and a ping are:
`docs/WALK_AWAY.md`.

## The card

The top of the card folds it to one line, its headline, and the same tap brings the card back. Each device
remembers the choice, so the next brief comes folded too. The fold tells HQ nothing: the brief is still live.

Closed, the card shows the facts, one primary button (Start N tasks, or Got it when nothing is offered),
Details and Skip today, on the phone and the web. Skip today is always there, so a brief you do not want
to act on is one tap, and the line that follows carries Undo. Details adds Later today and, when work is
offered, Got it.

## Two questions a brief asks by itself

A morning brief that carries the Park all row, and an evening brief that offers starts, each raise
one ordinary question card (`owner-ask`, once per kind per day, no chat behind it), so the answer is
one tap on the lock screen or in Needs you. The words are fixed and carry counts only
(`hq_tools::briefs::asks`).

- **Put N idle tasks away?** "Put all N away" runs the same call as the row (back to to do, nothing
  deleted). "Not now" does nothing.
- **Start N tasks for tonight?** "Start until 07:00" checks the tasks are still ready, then the
  answer carries `send`: the one sentence the app sends in the owner's own chat, which asks for a
  charter that runs until 07:00. It starts nothing by itself: the charter card that follows is
  still the owner's to confirm, and a reason comes back in `refused` when a task is no longer ready
  or the night is under two hours away.

What an answer does is chosen by the card's key (`brief-ask:<kind>:<day>`), in
`hq-web/src/brief_asks.rs`. An app that does not send `send` leaves the night ask answered and
nothing started.

## Settings

Owner preferences (`hq_db::owner_prefs`): `briefs.style` (`message` or `cards`), `briefs.morning`, `briefs.midday`, `briefs.evening` (`HH:MM` or
`off`), `briefs.suggest_work` and `briefs.say_nothing` (`true` or `false`). `daemon.daily_brief` is the
master switch.

## Budget

Briefs have their own cap (at most the number of enabled slots, never more than three a day) and are
not part of the shared nudge budget (`hq_core::types::is_budgeted_source`), so a brief never takes the
slot a broken backup needs and a tip never takes a brief's.

## Routes

Owner session only, never an MCP tool (a source-scan test in `crates/hq-web/src/briefs_api/tests.rs`
fails if a tool, the agent or the gateway names them): `GET /api/briefs/current`, and
`POST /api/briefs/{id}/` `ack`, `skip`, `snooze`, `undo`, `kickoff`, `suggestion` and `row-act`. Answering the
inbox item that points at a brief counts as handling it. `kickoff` starts nothing: it checks again
that each task is still ready, a computer can run helpers, fewer than three helpers run and an
allowance is left, then returns one fixed sentence naming task ids. The app sends that sentence as
the owner's own chat message, so the job card and its Allow still come first.
From the evening brief the sentence also asks for a card that runs until 07:00 in the owner's
timezone (`briefs::overnight_minutes`: the minutes to the next 07:00, at most 24 h, never past the 72 h
cap; a tap with under two hours to 07:00 keeps the usual limits). The number comes from the clock, not
from a task or a model, and the card shows its time and waits for Allow like any other.

## Night check and the overnight line

Two short lines, both read from the device with no model and no call to a computer. Design:
`research/always-on-agents-for-hq-2026-12-18.md` (slices 1 and 5).

**Night check** (evening brief, and the `night_ready` chat tool for any time). One row in the evening brief's "Still open"
section: all clear with when the job card ends, or the worst open line and how many more. It is never the reason an evening
brief is made, and `briefs.suggest_work: false` leaves it out. The tool gives every check with a mark (`ok`, `watch`, `fix`):

| Check | Fine when | Marked |
|-------|-----------|--------|
| hub | HQ runs on a computer, or the phone is on a charger | watch: on battery or cannot tell |
| computers | each answered the last look (within the hour) on a build that is not out of date | fix: not answering or none connected; watch: no look in an hour, or behind |
| awake | every answering computer is held awake while helpers run | watch: off, or HQ cannot see that computer's own setting |
| repo | a repository is in `github_write.repos`, a standing `repo:` rule or a job card | fix: none |
| card | a card is in force to 07:00 or later, or nothing is queued | watch: ends before morning, or ready tasks wait for a card |
| allowance | a lane has room | watch: every lane near its limit; no line when nothing could be read |

**Held for you overnight** (morning brief, in "Stuck"). Merges, publishes, sign-ins, access requests, commands, job cards and
other exact-call approvals raised since 18:00 yesterday that waited 30 minutes or more, counted by kind with the longest wait.
A request that was dismissed or ran out unanswered has no answer time and is left out. It names a kind of gate, never a task
title or the call behind an approval, and it never leaves the device.
