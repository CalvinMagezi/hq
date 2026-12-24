---
audience: owner
order: 86
summary: "How much HQ asks you, how to measure it, and what walk-away mode will and will not do."
updated: 2026-12-24
---

# Walking away from HQ

The point of HQ is that you send work off and put the phone down. Today that does not fully hold:
you keep the screen on to approve step after step, and when you do leave, host work stops waiting
for you. This page says how to **measure** that load now, what is **known to cause it**, and what
**walk-away mode** will do. Design: vault note
`HQ-Walk-Away-Hosts-Tiny-Models-Kibiina-2026-12-20`, sections H.0 and 2.

**Skip permissions** (`docs/security/SKIP_PERMISSIONS.md`) takes this mode's place on the web and in the
Mac app: it has no end unless you set one, and covers more. The phone app still has the walk-away clock.

**Status:** measuring and walk-away mode are built. What the mode does is in
`docs/security/WALK_AWAY.md`: while it is on nothing asks, and what HQ does not do without you is one
list at the end. The trusted runner, lock-screen answers and the rest of the plan are not built.

## Measure it

Read the load before a change and again a week after it. Counts only, never a command's arguments,
a path or a message.

| How | What it gives you |
|-----|-------------------|
| `hq approvals census --days 7` | The class view (commands, outward, HQ settings), then the same window **by source**: exact-call approvals by tool, helper dialogs by kind, sandbox grants you had to decide, `ask_owner` questions by risk, other gates (merge, publish, sign-in) by producer; every `host_run` command shape that asked; the tools a connected agent's cards were for; helper policy escalations; and the load line |
| `approvals_census` over MCP | The same by-source view as JSON, for a remote session or the claude.ai connector. Read-only. Not in the phone chat's tool list. The one MCP read of the approval log, and a flagged exception in `docs/security/ADOPTION_DATA.md` |
| The morning brief | One row in the Allowance group, "HQ asked you 14 things in the past day. 3 notices came while you were away". Never the reason for a brief, and no row on a quiet day |
| `hq approvals stats` | The command shapes that cost the most waiting |

### What the two numbers mean

- **Ask**: one thing HQ put to you that needed an answer: an exact-call approval, a helper dialog, a
  sandbox grant you had to decide (a grant HQ's own policy settled is not an ask), or an
  `ask_owner` question. Other action-needed inbox items (merge, publish, sign-in) are counted under
  "other gate", each once.
- **Helper-hour**: one hour one helper session was alive, from its start to its last update (to
  now while it still runs and was updated in the last 6 hours), clipped to the window. It is an
  approximation: a session that sits idle and open still counts.
- **Away-hour**: a clock hour (UTC) in which you sent no chat message and opened no inbox item.
  Sleeping counts as away, so a night shows many away-hours and few pings if quiet hours held them.
- **Ping**: an item that needed you and was raised in an away-hour. It counts what HQ raised, not
  what a phone buzzed: the phone's own alerts are not recorded.

A rate is left out when the denominator is too small to mean anything (under half a helper-hour,
under one away-hour). A window with no asks and no pings has no line.

## What caused the asks

Read from the code on 2026-12-20. Items 1 and 2 are fixed, and a turn in item 3 now raises a card
(`WHAT_HQ_ASKS.md` says what asks today):

1. **`host_run` from HQ's own chat.** A look (`ls`, `cat`, `git status`, `gh ... view`) runs with no
   card. Git, build and test commands inside one of your work folders ran with no card too
   (`agent_host.host_run_unasked_in_work_folders`). Everything HQ had no name for asked: installs,
   scripts, `sh -c`, and any command outside a work folder. Now a command asks for what it can do,
   not for being unknown: project work runs, and an unknown command runs sealed off.
2. **A charter does not cover `host_run`.** The gate checks whether a call asks for a reason of its
   own (`always_ask`) before it asks the charter, and every `host_run` that is not a plain look
   asks for its own reason. So a charter that lists a build in a repository does not lift the card
   for `cargo run` in it. `docs/security/CHARTERS.md` said otherwise until this page was written.
   Fixed with walk-away mode: the "changes the computer" ask is liftable, the hard asks are not
   (`docs/security/WALK_AWAY.md`).
3. **HQ's own turns have no approval store.** A pulse, driver or follow-up turn that calls
   `host_run` was refused rather than asked, so host work stopped when you left.
4. **The phone shows buttons only when notification details are on**, and the phone is unlocked. A
   card waits 60 seconds inside the turn, then parks. `host_run` is risk class R2, so neither the
   watch path nor "Approve all (low risk)" includes it.
5. **HQ holds no wake lock while helpers run**, and the hour-long unplugged, screen-off test has
   never been run.

## What walk-away mode is

`docs/security/WALK_AWAY.md` has what it covers, the floor, restore points and what happens to the things it sets aside.

One toggle in the chat header with a duration (1 hour, 3 hours, until 07:00, custom; never more
than 24 hours, never indefinite). While on, HQ carries on without asking for everything under a
small hard floor, records a restore point before each writing step, and ends with one summary: what
was done, what waits for you, what failed, and Undo on each reversible step. It switches itself off
at the end time without exception.

It does not do these without you, even then: spending money, messages to other people in your name, production deploys
and publishes, merges and pushes to `main` or a release branch, HQ changing its own security, deletes
no restore point covers, and anything outside text asked for beyond the work you gave. Helpers stay
sandboxed; walk-away removes questions, not walls. Those items are set aside for the list at the
end.

The plan, in order: gate fix and the mode itself, then the trusted runner with `hq undo`, Codex
parity, lock-screen answers, a wake lock, and a learned risk score that starts in shadow. None of it
is on yet.
