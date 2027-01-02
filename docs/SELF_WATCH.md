---
audience: owner
order: 87
summary: "HQ notices crashes, slower pages, filling disks and its own jobs that stopped, tells you once and changes nothing by itself."
updated: 2027-01-01
---

# HQ watching itself

HQ looks at how it has been running every quarter hour, without a model, and says when something
got worse. It proposes. It does not fix, buy or add anything by itself.

## What it sees

| What | Where it comes from | When you hear |
|------|--------------------|---------------|
| HQ panicked | `panics.log` in HQ's folder, written by the panic hook (place and build, never the message) | once |
| Phone app crashed, stalled or hit a native crash | the app writes it down and sends it when HQ answers | once |
| HQ on the phone stopped by itself, or took over two minutes to answer | the app writes down the exit code or the start step and sends it when HQ answers | once |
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

## Is everything that should run running?

The same quarter-hour look also checks that HQ's own machinery is going.

| What | How it is seen | When you hear |
|------|----------------|---------------|
| A background job keeps failing | each job records how its runs end | three times in a row, or once for a daily or weekly job |
| A background job stopped running | the same record | late by three of its own intervals and two hours |
| A chat relay is not answering | its status file | after half an hour |
| Search is not following edits, or meaning search is falling behind | the watcher's and embedder's reports | after half an hour |
| The backup is failing or old | the backup folder | after half an hour |
| A model provider turns HQ's calls away (sign-in, key or credit) | the record every model call leaves: three refusals since the last one that worked | after half an hour |
| Google ended a sign-in | HQ asks Google for a short pass four times a day, and every use says too | after half an hour |
| GitHub ended HQ's sign-in | the connection's own record | after half an hour |
| The whole scheduler stopped | its sign of life, watched from the web side | after two looks, a quarter hour apart |

Each thing is said once, in at most one notice a day, and the notice goes away when everything works
again. Nothing is restarted or repaired. What is only not set up (no backup, no paired computer) is
never announced: it is listed when you ask.

For model providers and GitHub, nothing is asked: HQ only reads how its own calls went. So a provider
that HQ has not called in a week is not judged.

Google is the one check that goes out of the device. Four times a day HQ asks for a pass with the
sign-in Google itself issued, throws the pass away and reads nothing in the account. The Lockbox's
record of uses shows each check. Turn it off with `daemon.google_sign_in_check: false`; HQ then
notices an ended sign-in only when it next uses it.

Ask "what is wrong with HQ?" and HQ reads `diagnose`; `diagnose` with `about: system` adds the table
of jobs. `host_overview` returns the same result as `all_running`. The error of a job that reads
outside text (mail, meetings, web pages, helpers) is never repeated.

If the whole process is down, nothing inside HQ can say so. What keeps HQ running (the phone app,
launchd, systemd) restarts it.

## What is kept, and where

Everything stays in the database of your own HQ: a fingerprint, the build, a file and line, the
error's name (quoted text, paths and ids are taken out), counts, and times by route template such as
`/api/task/{id}`. No request, answer, note, message or full address is kept. None of it is sent to a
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

`hq_tools::kept::release`, `kept::room` and `kept::running`, `hq_db::self_watch` and `hq_db::daemon_jobs`, `crates/hq-web/src/self_watch_api.rs`
(`POST /api/faults`), `apps/hq-web/src/lib/faults.ts`,
`apps/android/.../data/FaultReports.kt`, the `self-watch` daemon task.
