# Adoption data stays on the device

HQ keeps a picture of how the person uses it, so that it can show them what else it can do and so
that the owner can see whether changes make it more useful. That picture is private. It is never
sold, never shared with a third party, never sent to a model provider and never posted anywhere.
It exists only on the machine that runs HQ (a phone or the owner's own server) and is used only by
HQ itself, for the person it describes.

This page says what the data is, where it may go, and what enforces that.

## What counts as adoption data

Anything derived from the person's own activity that describes how they use HQ:

- which capabilities they have used and which they have never tried (`used` in
  `hq_tools::capabilities::Offer`);
- what each tool call did, kept with the call (`tool_usage.operation`, migration 305): a fixed tag
  such as `sheet`, `slides`, `template`, `done` or `none`, worked out on the device from the call
  (`hq_tools::capabilities::operation`), never a file name, path, argument or message text;
- the weekly numbers in `hq_tools::capabilities::adoption::AdoptionReport`: time to first useful
  result, capabilities used, corrections, active days, return in week four;
- the weekly digest item built from them (source `adoption_digest`);
- the offers shown under replies and how the person answered them (`offer_log`, migration 109:
  the offer's kind, when it was shown, Yes or Not now, never any message text), and the 30-day
  mute that two "Not now" answers in a row set.

It is computed on the device from records HQ already keeps there (chat messages and the tool-call
log in `.vault/_data/vault.db`), with no model.

## Where it may be used

| Use | Where it is shown | Leaves the device? |
|---|---|---|
| Ordering the empty chat's chips, untried capabilities first (`GET /api/capabilities`) | the owner's web app and phone app | no |
| The weekly digest in the inbox | the owner's web inbox and phone app | no |
| The offer under a reply, and its answer | the owner's web and phone chats; `offer_log` | no |
| The "Now" suggestions (`GET /api/suggestions/now`): at most two lines built on the device from tasks due, tasks waiting on the owner, topics gone quiet and open matters, and what the person did with them (shown, tapped, dismissed, ignored) kept in `offer_log` under `now:<key>:<day>` with the key and kind only (`hq_db::now_suggestions`); no language model and no provider sees any of it | the owner's web and phone chats | no |
| A next step for a task the turn worked on, chosen by comparing the task with invented examples using the on-device embedder (`hq_tools::capabilities::next_step`); no language model and no provider sees it, and only its kind is logged | the owner's web and phone chats; `offer_log` | no |
| A next step the owner scheduled, kept in `offer_schedule` until it comes back in their chat; the inbox item says nothing about the task and is never web-pushed | the owner's web and phone chats and inbox | no |
| What the person said about a type of offer or pill (`offer_type_memory`: Not now, Never show, Fewer like this) and a Later offer waiting for its one resurfacing (`offer_later`); the Later inbox item is device-only and never web-pushed. `GET /api/offers/summary` shows the counts, `POST /api/offers/clear` forgets them (`docs/plans/offers-later.md`) | the owner's web and phone apps | no |
| Standing rules suggested from what the owner typed (`standing_rules`: the sentence, how many days it came up, whether it was kept, and how many times it was said again after a Keep) and the weekly digest lines about them (`docs/STANDING_RULES.md`). The inbox item carries the sentence, so it is device-only and never web-pushed | the owner's web and phone apps | no |
| What recall did for each message (`memory_recall_log`): note numbers, counts and timings, never a message or a note's words; deleted after 30 days. Not adoption data and never sent anywhere; it feeds `hq memory recall-report` only | the terminal of the machine HQ runs on | no |
| Every settled owner approval decision (`approval_decisions`, migration 205): tool, stripped command shape (program and leading subcommand words only, never argument values, paths, flag values or message text), folder class, taint source if any, verdict, and seconds waited. Written only from owner answer paths and expiry; no model or tool writes it. One read-only exception, `approvals_census` (below): feeds `hq approvals stats` and that tool only | the terminal of the machine HQ runs on, and the answer of the `approvals_census` MCP tool | counts, wait seconds and stripped command heads, to the MCP client that asked |
| Screen time on the phone (Android's Usage access, `apps/android/app/src/main/kotlin/example/hq/spike/usage/`): the apps used most, per day or week, shown in the phone's Settings and as package ids and milliseconds to the HQ launcher on the same phone. Nothing is stored (Android holds the history), and `UsageBoundaryTest` fails the build if the code can reach HQ's client, the network, a log or a file | the owner's phone and the HQ launcher on it | no |
| Apps opened from the HQ home screen (`apps/android/home/.../HomeSuggestions.kt`): app id and time of the last 400 opens, used to order the suggested apps row. Kept in the launcher's private files, left out of backups, and deleted when the row is turned off. The launcher has no network permission and the build fails if it gains one | the owner's phone, in the launcher only | no |
| `hq adoption` and `hq offers replay`, the same numbers on the command line | the terminal of the machine HQ runs on | no |
| The 30-day review (`hq_tools::capabilities::review`), part of the same report: per capability, whether it worked on two or more days, on one, was tried and failed, cannot be told, was not tried or is not available, and what stands in the way. Catalog wording and fixed words only. The weekly digest names what failed and what was used once | `hq adoption`, `GET /api/adoption`, the weekly digest item | counts and catalog wording, to a signed-in computer |
| `hq audit [--days N]`, local tool and model usage counts (`tool_usage`, `task_outcomes`, `usage_daily`, `hq-cli/src/commands/audit.rs`): calls and failures per tool, tools never called, calls by origin, model calls by day and, for the owner's own chats, which tools worked, failed or were not called; never arguments, message text, stored errors or paths, and never a tool in any prompt | the terminal of the machine HQ runs on | no |
| `GET /api/adoption` and `GET /api/offers/replay`, the same numbers for `scripts/phone-hq.sh` | a computer the owner signed in as a device | counts only, to that computer |
| Experimental tool predictor shadow report (`GET /api/tool-predictor/report`, `scripts/phone-hq.sh tool-predictor`) | a computer the owner signed in as a device | counts and availability only, to that computer |
| How each call of a chat turn got to the model and how it ended (`tool_call_routes`: tool name, route, outcome, session id) and what a tool's schema sent ahead added in bytes (`tool_routing_events`). Never arguments or message text. Cleared with the call records (`usage_ledger.tool_call_days`). It feeds the predictor report above only | the same report | no |

These routes sit behind the web token or a signed-in device token
(`docs/security/WEB_AUTH.md`); MCP keys and claude.ai connector tokens cannot reach it.

### The one MCP exception: `approvals_census`

The owner chose (2026-12-20, `docs/WALK_AWAY.md`) to be able to read the approval load through MCP,
so the number can be taken before and after a change meant to cut asks. `approvals_census`
(`crates/hq-tools/src/approvals_census.rs`) is read-only and answers with counts per source, the
seconds answered asks waited, dialog kinds, producer names, the stripped command shapes of `host_run`
asks (program and leading subcommand words) and two rates. It never answers with an argument value,
a path, a message or a title. It is built for the MCP surface only: it is not in the phone chat's tool
list, so the on-device chat prompt does not change. The guard test
`no_tool_or_mcp_reads_or_writes_approval_decisions` skips exactly that one file by name.

## Where it may not go

- **A model provider.** The "Things you can offer" block in the agent's prompt
  (`hq_tools::capabilities::prompt_block`) is built from the catalog and this install only. Its
  signature takes no usage, `capability_block` in `crates/hq-agent/src/builder/prompt.rs` opens no
  database, and `the_models_prompt_does_not_change_with_what_the_person_used` builds one session on
  a fresh vault and one on a vault where every capability was used and checks the block is
  identical.
- **Web push.** A push travels through Google's, Apple's or Mozilla's push service. Items whose
  source is in `hq_core::types::DEVICE_ONLY_SOURCES` are never pushed, even with
  `web_push.push_all: true` (`adoption_data_is_never_pushed_even_with_push_all`).
- **Chat relays.** Telegram and Discord carry chat only (`CLAUDE.md`); nothing in this code path
  posts to them.
- **Anyone else.** HQ has no analytics or telemetry endpoint and none may be added for this data.
  `crates/hq-tools/tests/adoption_stays_local.rs` fails if the modules that read or report
  adoption data import an HTTP client, a model client, the relays, web push, sockets or child
  processes.

## Reading the numbers from a phone

`scripts/phone-hq.sh adoption` and `scripts/phone-hq.sh offers replay` ask the phone's HQ for the
two reports over the bridge (`GET /api/adoption`, `GET /api/offers/replay`, with a device token the
owner hands out from Settings, Devices and can sign out there). The phone computes them; only the
answer crosses, and that answer is counts and the catalog's own wording, never a message.
Do not copy `vault.db` or chat history off the phone to compute these elsewhere: a laptop session,
and above all an AI coding session, would then hold the person's chats, and a coding agent sends
what it reads to its model provider.

## Tool predictor shadow report

The hub compares a nearest-neighbour predictor using its cached Model2Vec embedder with the
existing keyword ranker. It evaluates up to 1,000 linked native turns from the past 30 days, with
Private, off-the-record, relay and MCP messages excluded. This route requires a web or signed-in
device token even on loopback. If the local embedder is unavailable, its scores are absent.
The report saves nothing and leaves the chat prompt and tool list alone.

The session-to-message link is recorded when native chat starts a run. Topics reuse those same
messages. The report counts messages without a link and tool rows with no link to an eligible
turn. It reads search hits and misses from routing telemetry. A tool call counts as deferred
when the same run recorded activating the tool, so direct calls without a recorded activation
are outside that measure. Each tool name counts once per turn. The nearest-neighbour predictor
scores cosine similarity thresholds of 0.40, 0.60 and 0.80 and only learns from labels recorded
before the turn being scored. The keyword replay uses the hub's current registered tool hints
and native tiering rules. Its input catalog can differ from the historical chat catalog.

## "I can also do this for you"

Telling the person about something they have not tried is the reason this data exists, and it is
done on the device:

- the empty chat already puts untried capabilities first;
- after a reply to the person's own message, HQ runs deterministic detectors on that message
  (`hq_tools::capabilities::offers::for_turn`) and may attach one offer to the reply's saved meta
  (`chat_messages.meta.offer`: its kind, the line, and what Yes sends). The web and phone apps
  draw it under the reply with Yes and Not now (`POST /api/offers/answer`). The model never
  decides an offer and is never told about one: the chat history it is sent holds message text
  only (`an_offer_under_a_reply_never_reaches_the_models_history`). An answer removes the offer
  from the reply and is kept only in `offer_log`.

A model may still offer a capability on its own, from the usage-free block, when the conversation
calls for it.

## What this does not cover

Stated plainly so nobody relies on more than is true:

- The raw records it is computed from (chat messages, tool calls) are the same ones every chat
  turn already uses: the conversation goes to the model the owner chose, as it always has.
  This page is about the derived picture of use, which does not.
- An agent with a shell on a full install can read files on that machine, `vault.db` included.
  Anything it reads goes to its model. Use `governance.bash.sandbox` and the agent sandbox profile
  (`docs/security/BASH_SANDBOX.md`, `docs/AGENT_HOST.md`) to narrow that.
- Backups (`hq backup`) contain the database, encrypted with the owner's key
  (`docs/BACKUP.md`). Where the owner keeps them is the owner's choice.
- HQ is open source. This guarantee is about the code in this repository; a modified copy can do
  anything. The tests above exist so a change here cannot weaken it quietly.

## Changing this

Adding a new kind of adoption data: put its code in one of the files the guard test reads (or add
the file to it), and if it produces inbox items, add their source to `DEVICE_ONLY_SOURCES`. A
report that prints adoption data prints counts and catalog wording only; `hq offers replay`'s
`a_report_serializes_with_counts_only` is the pattern.
Sending any of it anywhere new is a change to this policy, not an implementation detail; it needs
the owner's explicit decision in review and an update to this page.
