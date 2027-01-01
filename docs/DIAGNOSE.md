---
audience: owner
order: 89
summary: "When HQ is stuck it reads what is in the way and how to get past it, and it can tell a sleeping computer from a refused one."
updated: 2026-12-31
---

# Getting past a blocker

HQ used to stop at the last error it saw. It now has three ways to look further, none of which
calls a model or a computer.

## The `diagnose` tool

HQ reads it when a step keeps failing, before saying something could not be done, or when picking
up after a stop. You can ask for it too: "what is blocking you?"

| It lists | From | The route past it |
|----------|------|-------------------|
| Calls that keep failing | `tool_usage`, last 6 hours (up to 72) | depends on the failure |
| Cards and questions waiting on you | the inbox | named, never worked round |
| Helpers stopped at a prompt | the helper sessions | read and answer the prompt |
| Goals that paused or stopped moving | goals | the reason on record |
| Computers answering and not | pairing and the last look | use one that answers |
| Helpers cooling down on allowance | lane records | another lane |
| Work parked until a computer returns | waits | nothing to do |
| HQ's own faults | the self-watch | see [SELF_WATCH.md](SELF_WATCH.md) |
| HQ's jobs and parts that are not running | the self-watch | see [SELF_WATCH.md](SELF_WATCH.md) |

With `about: system` it also lists every background job and how it last went.

A call that failed and has worked since is counted and left out.

## Advice at the point of failure

A failed tool call now says what to do next when HQ knows the kind of stop: a computer that does
not answer (`host_list`, `wait_for_host`), a helper that is not signed in (`helper_setup`), an
allowance that ran out (`allowance`), or a call that timed out but may have happened.

## Before giving up

When a reply in the web chat is about to end on "I couldn't", HQ is asked once for another route
and is shown, in a few lines, what is on record: the tools that keep failing, computers that do not
answer and how many cards wait on you. Only tool names, computer names and counts, never the text
of an error or a card.

## A sleeping computer

From HQ's end a paired computer that went to sleep used to look like a refused key. When it has not
been connected for more than three minutes, the error now says how long, and that it is most likely
asleep, switched off or off the network. HQ cannot keep a closed laptop awake on battery. It can
do the work on another computer, or wait with `wait_for_host` and carry on when it is back.

## What is kept from the model

The text of an error is repeated only for HQ's own tools that do not read outside content. An error
from a web page, an email or a connected app's server is counted, not quoted.
