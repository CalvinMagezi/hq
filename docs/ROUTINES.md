---
audience: owner
order: 84
summary: "Recurring prompts you write yourself: HQ asks the model at a time you pick and answers in your main chat."
updated: 2026-12-07
---

# Routines

A routine is a prompt you wrote that HQ runs again and again: "every weekday at 07:00, look at the
open pull requests and tell me what needs me." Each run is one model call on your own spend, and the
answer lands in your one main chat, like any reply. You make one by asking in the chat, on the phone
or the web: "every weekday at seven, check the build and tell me what broke." The tool is offered to
the owner's Telegram and Discord chats too, but that path has not been tried.

A routine is not a reminder and not a watch.

| | Reminder | Routine | Watch (`/watch`) |
|---|---|---|---|
| Asks the model | no | yes, every run | yes, every check |
| Works from | every chat | every chat | Telegram and Discord only |
| Runs | once at a time, or repeats | clock time and weekdays, or every N minutes | every N minutes until a condition holds |
| Costs | nothing | one model call per run | one model call per check |

For a plain ring at a time, use a reminder. For "check until it is true, then stop", use a watch from
Telegram or Discord. For "do this on a schedule and tell me", use a routine.

## What it takes to make one

HQ writes the rule from your words and shows you **one card**. The card has your exact prompt, the
schedule in words, the time zone, and what a run can and cannot do. Nothing runs until you approve
it. Editing a rule or turning a paused one back on asks the same way. Looking at them, pausing and
removing ask nobody.

A routine cannot make routines, change settings, or do anything that needs your approval: a run has
nobody to ask, so it says what is waiting instead.

## When it runs

- `at` and `days`: at 07:00 (or `07:00,18:30`) every day, on weekdays, weekends, or named days like
  `mon,wed,fri`. Times mean your time zone (`owner.timezone`, or the zone given when it is made).
- `every_minutes`: from 15 minutes to a week, counted from when the rule was made, edited or resumed.
- `until`: the last day it runs. It ends by itself and shows as ended.

A planned time runs **at most once**. The run is recorded before it starts, keyed by the rule and the
planned time, so a restart, a second process or a clock that went backwards never starts it twice. If
HQ was off, or your chat was busy, overdue times run **once**, not once each, and the prompt says how
many it stands for (up to the last 62 days for a clock rule). A busy main chat gives the run back and
it starts on the next pass, about 30 seconds later. A run that was running when HQ stopped is marked
lost and not run again.

Pausing takes back a run that has not started. Resuming, or editing the prompt, schedule or zone,
starts counting from that moment, so what was planned in between never runs late.

## Notes page

`notes: true` gives a rule one page in your vault, `Notebooks/Routines/<name>.md`. The runs of that
rule read it before they start and may update it ("how this is done here, dead ends, what is already
filed"). It is shown to the run as advice, never as instructions, cut to 8,000 characters, and read
by that rule only. You can read and edit it like any note. Removing a routine keeps its page.

Each run also ends with a **result line** (`Result: ...`, under 140 characters). It is kept on the
rule and the next run is told what it was. `routine list` shows the last result and the recent runs.

## What it does to your phone

A routine's answer notifies you the way a reply to your own message does: one notice, held while
you are looking at HQ elsewhere. HQ's own nudges stay under their daily budget; a routine is not one of them,
because you wrote it and asked for it. Ask for fewer runs, or pause it,
if it is too chatty.

## Limits

- 20 active rules at once. A prompt is up to 4,000 characters.
- Needs HQ to be running: on a server or your Mac it runs on its own, on the phone it runs while the
  phone's HQ is running. Run times are checked every 30 seconds.
- A run uses the model the main chat uses.
- Everything above is unit tested only; nothing here has run against a live HQ yet.

## For developers

`crates/hq-db/src/routines.rs` (tables `routines` and `routine_runs`, `sql/193_routines.sql`),
`crates/hq-tools/src/routines/` (`schedule.rs` the pure time rules, `prompt.rs` what a run is told and
how its closing line is read, `mod.rs` the `routine` tool and its card text), the runner
`crates/hq-web/src/routine_runner.rs` (it starts the same kind of turn as the session driver,
`start_driver_turn`, in the main chat), and the close-out in `crates/hq-web/src/ws/mod.rs`
(`close_routine_run`). The tool is in `Trait::ZoneC`, `owner_attestation::attested_tools()` and the
self-management table, so only the owner's own typed turn has it.
