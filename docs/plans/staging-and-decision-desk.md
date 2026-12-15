# Staging zones, assumptions and the Decision Desk (Wave D)

Status: slice 1 built, 2026-12-15. Source: the owner's note "Autonomous Long-Running Execution and
Assistant UX", sections 4 to 6.

## Goal

Code reaches the owner as one pull request because a branch is a safe place to iterate. Work that is
not code (documents, mail, money, calendar, research) has no such place, so HQ stops and asks. Give
each of those a staging zone and one handoff, so HQ finishes about 95% of the job unasked and the
owner decides once, at the edge where something leaves HQ.

## The shape

A **handoff** is a row in `handoffs` plus one inbox item (source `handoff`, owner only, device only,
never pushed). The owner's Approve on that item, or on the Desk, applies it. The `handoff` tool can
stage, list and withdraw; it cannot apply. Applying is in the owner's answer route, and a test keeps
tools, the agent and the MCP gateway away from it.

Every kind has the same four parts: the staging zone HQ works in freely, a short summary, the
**Assumptions made** list, and one sentence on what the tap does.

| Kind | Staging zone | The tap | Slice |
|------|--------------|---------|-------|
| document, research | a vault note (`Notebooks/...`) | file it, or replace the note it updates (old one to the trash) | 1, built |
| finance | a shadow ledger beside `_data/finance/ledger.md` | apply the confirmed rows to the master ledger | 2 |
| email | a draft held in HQ with recipients and vault attachments | send it | 3 |
| calendar | tentative holds, not on the phone's calendar yet | create the events | 4 |

## Assume and proceed

A minor ambiguity (chart type, slide order, folder) never pauses a run. HQ takes the sensible
default, keeps going, and lists the choice in `assumptions`. The list is written into the staged
note between `<!-- hq:assumptions -->` marks (so staging again replaces it) and repeated on the card.
The tool's own prompt line tells the model this; it is the same rule as "a question never stops the
job" in `docs/plans/unattended-work.md`, applied to the end of a job.

## Standing profiles (slice 5)

Recurring preferences attach by project or client tag. They build on standing rules
(`docs/STANDING_RULES.md`): same Keep step, same pinned-note budget, but a rule can carry a project
tag and is read only when the work carries that tag, so ten global rules do not become ten per
client. Handoffs already record `project`.

## The Decision Desk (slice 6)

One batched list of what waits for the owner, fed by what exists: staged handoffs, the Needs you
items, finished helpers awaiting a decision, the review queue. One item at a time with its
assumptions, Approve and Reject, and "Approve all that are safe" only for kinds whose tap is
undoable. A single daily digest line ("3 things wait for you") counts against the nudge budget, so
the Desk replaces many small pings instead of adding one. Phone first.

## Privacy

Nothing leaves HQ without the owner's tap. A staged draft is never pushed (the item is device only,
and `alerts_owner` is false for it). A handoff staged after outside text says so on its card. The
tool only writes under `Notebooks/` and never overwrites.

## Not in scope

Live progressive artifacts, mid-flight steering and visual self-QA are Wave C and have their own
thread. Lane failover, the stall watchdog and resume checkpoints are Waves A and B.
