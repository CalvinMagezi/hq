---
audience: owner
order: 83
summary: "Three short cards a day, built on the device with no model."
updated: 2026-12-17
---

# Daily briefs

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

## The card

Closed, the card shows the facts, one primary button (Start N tasks, or Got it when nothing is offered),
Details and Skip today, on the phone and the web. Skip today is always there, so a brief you do not want
to act on is one tap, and the line that follows carries Undo. Details adds Later today and, when work is
offered, Got it.

## Settings

Owner preferences (`hq_db::owner_prefs`): `briefs.morning`, `briefs.midday`, `briefs.evening` (`HH:MM` or
`off`), `briefs.suggest_work` and `briefs.say_nothing` (`true` or `false`). `daemon.daily_brief` is the
master switch.

## Budget

Briefs have their own cap (at most the number of enabled slots, never more than three a day) and are
not part of the shared nudge budget (`hq_core::types::is_budgeted_source`), so a brief never takes the
slot a broken backup needs and a tip never takes a brief's.

## Routes

Owner session only, never an MCP tool (a source-scan test in `crates/hq-web/src/briefs_api/tests.rs`
fails if a tool, the agent or the gateway names them): `GET /api/briefs/current`, and
`POST /api/briefs/{id}/` `ack`, `skip`, `snooze`, `undo`, `kickoff` and `suggestion`. Answering the
inbox item that points at a brief counts as handling it. `kickoff` starts nothing: it checks again
that each task is still ready, a computer can run helpers, fewer than three helpers run and an
allowance is left, then returns one fixed sentence naming task ids. The app sends that sentence as
the owner's own chat message, so the job card and its Allow still come first.
From the evening brief the sentence also asks for a card that runs until 07:00 in the owner's
timezone (`briefs::overnight_minutes`: the minutes to the next 07:00, at most 24 h, never past the 72 h
cap; a tap with under two hours to 07:00 keeps the usual limits). The number comes from the clock, not
from a task or a model, and the card shows its time and waits for Allow like any other.
