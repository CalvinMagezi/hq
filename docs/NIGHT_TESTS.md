---
audience: owner
order: 88
summary: "While you sleep, helpers on your computers attack, use and build a fresh copy of your projects and file what they find. Off until you say yes."
updated: 2026-12-27
---

# Night tests

While you sleep HQ starts coding helpers on your computers to test the projects you list, using
agent allowance that would otherwise go unused. In the morning there is one item saying how it went,
and each fault found is a task.

It is off until you list a project. HQ only reports: it fixes, pushes and publishes nothing.

## Turning it on

In HQ chat say, with your own repositories:

> Turn on night testing for `<owner>/<repo>` and `<owner>/<other-repo>`

and approve the card. That card is your yes to HQ starting these helpers without asking again.

To stop: "Turn off night testing", or press Stop everything. Helpers already testing are stopped.

| Setting | Default | What it does |
|---|---|---|
| `night_tests.repos` | empty (off) | the repositories to test |
| `night_tests.computers` | empty (any) | computers, by host name, that may run them |
| `night_tests.start_hour` | 1 | your hour from which runs start, for five hours |
| `night_tests.runs_per_night` | 3 | most runs that reach an end in a night |
| `night_tests.min_allowance_left` | 40 | an agent is used only with this much of its allowance left |

To try it in the daytime, on a day nothing has run yet, set `start_hour` to the current hour.

## What a night does

Every ten minutes HQ looks. Within the window it starts one helper on each free computer until the
night's limit is reached. Each run is one project and one of three kinds, taking whichever had its
last turn longest ago:

- **break in**: can outside input steer it, can secrets be read, does anything on the network
  answer without signing in, can files outside what was allowed be reached.
- **use it**: install from the README, do the main tasks, make mistakes, try a bad connection.
- **tests and build**: the project's own checks and its release build on a clean copy. A repository
  with `scripts/device-bench.sh` also runs it on a Mac, which walks a separate test copy of the app
  on a plugged-in phone.

Agents are chosen from your review routing. One paid by the call, one kept for HQ itself and one
below the allowance limit are never used. An agent with a current reading goes first, the night is
spread across agents, and allowance about to lapse is spent first.

Choosing what to run, where, and what to file is plain code. No model of HQ's runs.

## Power cuts

A computer that stops answering does not stop the night: the others carry on. If it stays off, its
run is closed after three hours, may be tried again on another computer, and its helper is stopped
when it returns. If it comes back sooner and the helper is gone, the run is recorded as ended without
a report. If nothing answered all night, the morning item says so.

HQ itself must be up: the night runs from the computer or phone that runs HQ's daemon.

## Results

- One Inbox item each morning, on your devices only, never pushed.
- A task under **Night tests**, in your personal space, for each project and check that failed, so
  a night cannot flood your tasks. The check failing again adds a comment. If its task was marked
  complete, a new one is filed. A task's text quotes the helper, which nobody has checked yet.
- "What did the night tests find?" in chat (`host_overview`).

## What the helpers may do

Each is told to work only on its own copy under `~/hq-night/`, with a temporary HOME and made-up
data, never to touch a live server, real data, a phone (except through the bench script above) or an
account, and never to push, publish or fix anything.

Those are instructions. What enforces limits is the ordinary helper sandbox (see
[Agent sessions](AGENT_SESSIONS.md)): it walls off HQ itself, other agents' logins and credential
stores, and otherwise a helper has the computer and the network, as any helper you start does. A
helper is not physically prevented from using a git login it can read. Turn night testing on only
for repositories you would let a helper work on while you watch.
