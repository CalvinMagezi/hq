---
audience: owner
order: 87
summary: "HQ notices crashes, page errors, slower pages and filling disks after an update, tells you once and changes nothing by itself."
updated: 2026-12-26
---

# HQ watching itself

HQ looks at how it has been running every quarter hour, without a model, and says when something
got worse. It proposes. It does not fix, buy or add anything by itself.

## What it sees

| What | Where it comes from | When you hear |
|------|--------------------|---------------|
| HQ panicked | `panics.log` in HQ's folder, written by the panic hook (place and build, never the message) | once |
| Phone app crashed, stalled or hit a native crash | the app writes it down and sends it when HQ answers | once |
| A web page hit an error | the page sends it | from the third time |
| A screen got slower | read times per API route: last day against the week before | at least twice as slow and half a second more |
| A route or a tool fails more | the same comparison, for failures | a clear rise, never one or two |
| A disk is filling | this device and connected computers, one reading a day | two weeks or less until the floor |

Faults make at most one notice a day, holding everything new. Disk notices are one per disk.
Both count against the daily limit on HQ's own nudges, and never go to push
(`DEVICE_ONLY_SOURCES`).

A bug counts as fixed when it has not happened for two days, one of them on a newer build. A slow or
failing route counts as fixed when its numbers are back to what they were before. The baseline is
kept from the day the problem was found, so a bad week does not become normal.

## What is kept, and where

Everything stays in the database of your own HQ: a fingerprint, the build, a file and line, the
error's name (quoted text, paths and ids are taken out), counts, and times by route template such as
`/api/task/{id}`. No request, answer, note, message or full address is kept. Nothing is sent to a
model or a third party.

## Ask about it

`host_overview` returns `runs_well` (each open problem with its place, builds, count and what would
show it is fixed) and `room` (each disk and its days left). Ask HQ in chat "what is wrong with HQ?".

## Not covered

- How long a chat reply takes: it depends on the model, not on HQ.
- How long a screen takes to draw on the device. Only the server's part is timed.
- Crashes of the macOS desktop app.
- The number of helpers or model allowance, which lane budgets already report.

## Code

`hq_tools::kept::release` and `kept::room`, `hq_db::self_watch`, `crates/hq-web/src/self_watch_api.rs`
(`POST /api/faults`), `apps/hq-web/src/lib/faults.ts`,
`apps/android/.../data/FaultReports.kt`, the `self-watch` daemon task.
