# HQ audit: the assistant, agents working together, and scale (2026-12-08)

Read against `main` at `cc7386f`. Nothing in the product was changed. The only code edit in the
pull request that carries this file is a one-word test fixture rename that turns `main` green again
(section 1.4).

## How to read this

Each claim carries one of these marks.

- **Live**: read from the owner's running HQ through its own MCP tools (read-only calls) on
  2026-12-08 around 12:00 UTC, or from the GitHub API.
- **Code**: I opened the file and the line says what I describe.
- **Inferred**: I reasoned from what I read and have not seen it happen.
- **Notes**: taken from project memory notes written by earlier sessions, not re-checked here.

What I could not see: the phone itself, a real Topics main chat, per-dialog breakdowns (only totals),
peak parallelism, Mac CPU, memory and disk load, and which store the MCP endpoint I reached is
(I believe it is the hub, because its host list names the Mac as a remote host and the endpoint is the
desktop app's loopback address, but I did not verify that). I ran no tests and no builds.

## Summary

1. HQ **starts** work very well and **finishes** it badly. The delegation machinery is large and
   mostly sound (1,154 helper sessions recorded, leases, worktrees, quotas, drive, policy). The loop
   closes on a human: 811 tasks sit in `ready_for_review` (live), verification runs in `shadow` and
   the no-model local pass is off (live). A helper that has no HQ session tools leaves three machine
   lines on its task and nothing else: no summary, no branch, no link, no checkpoint (live, sampled on
   one task, plus code). That one gap is why verification answers "inconclusive" and why a second
   agent cannot pick the work up.
2. **No new handoff table is needed.** The durable record already exists: task, leases, checkpoints
   (`task_checkpoints`), typed links, task events, and a context packet built from them. What is
   missing is that HQ fills it in at the end of a turn from facts it can read without trusting the
   agent (git, the host, `report_done` where present). Section 3.3.
3. The cross-agent plumbing is better than the earlier notes suggest, with three real weak points:
   a finished helper's report to its lead is taken from the screen (code), a message is marked
   delivered before it is typed (code), and the lanes the owner uses most (Antigravity, Cursor, pi)
   cannot call HQ at all in a terminal (code, `docs/techdebt/session-tools-cursor-agy-pi.md`).
4. **Scale is limited first by the owner's attention, then by lane allowances, then by CI and merge
   mechanics, and last by compute, context and money.** Vault size, the database and model cost are
   nowhere near a limit (section 5).
5. `main` is red right now (issue 1089). The private personal-data scan runs only after a merge, so a
   leak lands first and is found later (section 1.4). Pull request 806, the top item of the 12-03 audit
   (config written through one checked, atomic path), has been open five days.

Decisions only the owner can make are in section 6.3. Start-tonight work is in section 6.4.

## 1. Where HQ stands

### 1.1 Status by area

Tiers: **device** = seen working on the owner's phone, Mac or real model; **real build** = run as a
release-style build on Linux with a scripted model or fake agent (Notes: `real-build-test`);
**tests** = unit or CI only; **not built**.

| Area | State | Evidence tier | Changed since the 12-03 to 12-05 audits |
|------|-------|---------------|----------------------------------------|
| One chat, search, fold, memory | Built | tests; fold recall with a real model still "Not run" (Code: `docs/plans/one-assistant.md:50`) | Unchanged on the unmeasured part |
| Topics (rooms, router card, folds, relays, helpers, undo) | Whole suite built, card on by default | real build; nothing measured on the live main chat (Notes) | New since 12-03 |
| Phone (hold-home, Settings cards, Topics UI, outbox) | Built, Android compiled in CI only | tests; the A32 checks are still pending (Notes) | Much larger; same "never run on the phone" caveat |
| Share and Open with HQ | Pull request 1088 open, CI clean | tests | New |
| Web | Built | mocked browser; a hydration error remains on unknown routes (Notes) | Improved |
| Desktop app (terminals, sidebar, helpers, presence, mods, one-tap update) | Built | partly Mac-tested on 12-07; the later pull requests are not (Notes) | New since 12-03 |
| Desk bridge (HQ reads and types into desktop terminals) | Merged | Linux sockets only. **Live**: the Mac host answers with build `0.9.1-main.1000` and refuses `desktop.look` ("not allowed through the gate"), so it is not usable on that machine until the host is updated | New |
| Host tools (`host_run`, probes, background jobs, `host_update`) | Merged | real build; first Mac install is manual (Notes) | New |
| Routines, reminders, nudge budget, Now strip | Built | real build (a scheduled run reached the main chat); reminders ring only while the daemon runs | New |
| Office (sheets, Word, decks) | Built | checked in LibreOffice only | New |
| Vault (pins, topic notes, filing, `#tag`) | Built | **Live**: 889 notes, 2,176 links, 15 dead, 450 notes (51%) unlinked, one project folder under three spellings | Better; filing advice added |
| Helpers (fleet of coding agents) | In heavy daily use | **Live**: 1,154 sessions recorded, 500 most recent summarised in 4.1 | Same engine, more guards |
| Release and CI | 98 merged pull requests in the last three busy days (**live**, GitHub) | CI median 21 min | `main` red now |

### 1.2 What the 12-03 audit found, and where it stands

- Relay silent death: fixed. `hq doctor` now reads a relay heartbeat (Code: `commands/doctor.rs:527`).
- "The AI service isn't answering" for every cause: fixed on the phone, which now words credit, limit
  and key cases apart (Code: `ChatBanner.kt`, `en.yaml` `chat_bar_ai_credit`). Not rechecked on web.
- Config written through one checked, atomic path: **open**, pull request 806, five days, 519 added
  lines (live, GitHub). It was the audit's second-ranked item. Config corruption is one of the few
  failures that stops HQ for good, so it should not sit.
- Fold recall measured with a real model: **still not run** (Code).
- Phone backup run on a real phone: still not run (Code: techdebt note).
- Android compiled but never run in CI: not rechecked.

### 1.3 The real picture of daily use (live)

The registry shows what the owner actually does with HQ: they start most helpers from outside HQ
(the MCP handoff, `origin: mcp`), with drive off, in per-task worktrees, across several unrelated
client projects, on several different coding lanes (judged from the dozen rows I could read, not the whole
registry). Leased time over the last 14 days: Claude Code sessions under their own task leases about
20 hours over 163 sessions, two Copilot-lean helpers about 13.7 hours each, and many Antigravity
helpers of 30 to 190 minutes. HQ's own chat spent about
$0.21 in seven days (724 chat calls). So the assistant on the phone and the workbench on the Mac are
both real, and the workbench carries the volume. Work on "assistant" quality that ignores the
helper loop misses where the hours go.

### 1.4 `main` is red, and why it got there

- Issue 1089 ("main is red: CI") has been open since 08:40 UTC. The failing job is "Personal-data scan
  (private denylist)" and it names one file, `apps/desktop/ui/src/terminals/format.test.ts` line 29,
  a fixture string naming a real organisation (live, job log).
- Cause: `ci.yml` runs that job only on `push` (it reads a repository secret, so it was written to skip
  fork pull requests). This repository has no fork pull requests, so every pull request merges without
  the check that main then runs (Code: `.github/workflows/ci.yml:471-485`). The leak merged on
  auto-merge, and every thread since has branched from a red main.
- This pull request renames the fixture. The real fix is to run the denylist job on pull requests whose
  head is in this repository (item 1 of the plan).

## 2. What is still missing from a true assistant

Ordered by how much it matters to the owner, not by effort.

**2.1 The loop does not close.** An assistant that takes work off you has to tell you what came back
and whether it is good. Today 811 tasks wait in review (live). The sampled task had been waiting
5.2 hours when I read it, with verdict "inconclusive, artifact: none". Everything needed to close it
exists: verification (shadow), the no-model local pass for merged green code, a sweep that sorts a
backlog into groups with no model and no spend (`docs/TASK_VERIFICATION.md`), a daily stale pass (set
to `report`; live: 13 in-progress tasks, 12 idle 27 to 71 days, mostly epics with open sub-tasks).
They are switched to observe only, and without evidence on the task they could not decide anyway.

**2.2 Delegated results leave no durable record** (3.3 below). A helper's output lives in a worktree
on a computer that may be asleep (3,835 silent host minutes, about 64 hours, across the last 500
sessions, live).

**2.3 Silent or slow failures the owner has to notice.** Two of the three configured hosts were
unreachable when I read (one missing its operator token, one refusing connections; live); the third
runs a build older than the desk bridge. HQ does alert after a host has been silent for a while
(Code: `session_supervisor/hosts.rs`), but "your Mac host is behind the hub" has no alert; it only
shows up as a refused call.

**2.4 Memory quality is unmeasured.** Folding, recall by meaning and English-only recall all have
techdebt notes saying "not measured" (`memory-meaning-not-measured.md`, `memory-recall-english-only.md`,
`scenario-whole-task-judging.md`). Daily-use quality here cannot be improved on guesses. One run of the
ignored fold test and the scorecard on the Mac gives the first number.

**2.5 Proactivity.** HQ's own nudges are capped at a daily budget at the one place they are emitted
(Notes: `nudge-budget`), and the Now strip, desk waits and weekly review lines exist. What it does not
yet do is the one proactive thing the numbers call for: say "811 are waiting, 140 would pass on
evidence you already have" once, with a button. Stay inside the retired-components rule in `CLAUDE.md`:
that is one Now-strip card built from task facts, not a returning digest generator.

**2.6 Dead ends in daily use** (Code and Notes): answering a waiting desk agent from the phone has no
design yet; a spawned helper may not `host_send` to other sessions (`SPAWNED_REFUSAL`); tool-less
lanes cannot report; the hold-home path and share path are untested on the A32; reminders ring only
when the daemon runs.

## 3. Agents working together

### 3.1 How context moves today

| Channel | Mechanism | Carries | Code |
|---------|-----------|---------|------|
| Owner or chat to helper | `harness_session_spawn`, `harness_session_handoff` (idempotent on `external_id`), steer, drive loop | goal, acceptance, task id | `harness_session/handoff.rs` |
| Helper to HQ | `report_done`, `report_blocked`, `command_request` (needs the `hq-session` MCP), else screen state detection | summary and output paths, blocks, commands | `report_done.rs` |
| Helper to helper | `agent_message_send` (a task comment of kind `message`, typed into the pane when idle), `team_roster`, `agent_delegate` | up to 8,000 chars of text | `a2a.rs`, `tasks/messages.rs` |
| Finished helper to its lead | a relay message with the helper's last reply | text taken **from the screen** | `a2a::report_to_parent`, `alerts.rs:187` |
| Desktop terminals | presence notes, `hq space` hooks, `desktop.look` and `desktop.term` through the host | who is where, what waits | `hq-host/src/desk*.rs` |
| Durable state | tasks, comments, leases, checkpoints, typed links, events, context packet, `context_note_write` | the mission record | `hq-db/src/tasks`, `hq-memory/src/context_task.rs` |
| Claude project threads (this kind of session) | repository, pull requests, project memory | decisions and results | outside HQ, no link to HQ tasks |

Limits already in force (Code): 60 messages per sender per hour, 10 delayed, 24-hour expiry, relay
chain cap of 3, team limits of depth 3, 8 live per tree, 5 children, nudge budget 8, 48 drive turns a
day, 3 helpers started through MCP at once, 2 from chat.

### 3.2 Where it is fragile

Each item says what is verified.

1. **A tool-less helper leaves no record.** Cursor, Antigravity and pi get no `hq-session` connection
   in a terminal (Code). The sampled Antigravity task has three comments ("launched", "finished a
   turn", "was stopped"), no checkpoint, no links, no summary (live). The comments quote no screen on
   purpose, because pane text is untrusted and task comments are read back as trusted (Code,
   `mission.rs` header). The git-based turn sentence added in pull request 968 is written by
   `mission.rs:137` when the host reports changes; it is absent on this task. I could not tell
   whether the host build predates it or the sentence is skipped for undriven sessions: **one live
   test settles it** (Inferred cause, unresolved).
   The Mac host also lists `agy-acp`, `copilot-acp` and `opencode-acp` profiles as installed (live),
   and `docs/AGENT_MESSAGING.md` says an ACP profile with `hq_mcp: true` does give Cursor and
   Antigravity the tools. The sessions I sampled used the terminal profiles. Whether those installed
   ACP profiles are configured with `hq_mcp: true` I did not check.
2. **A lead hears a screen, not a report.** `report_to_parent` quotes the text after the last Claude Code
   reply marker, or the tail of the screen for any other agent (Code). `report_done` exists and carries a
   summary and file paths, but the supervisor's finish path does not prefer it.
3. **Delivery is at most once and unacknowledged.** `claim_next_message` sets `delivered_at` before the
   text is typed and gives it back only if typing returns an error (Code). A crash between the two loses
   the message while the thread shows it delivered. "Delivered" means typed into the pane, never read.
   A message older than 24 hours is skipped silently and the sender is not told. One message goes per
   idle period, so a burst of five takes five idle turns. A message to a session that exited before
   delivery has no outcome on the sender's side. (All Code; none of it seen failing.)
4. **A restarted or resumed helper is not told where it stood.** The first prompt of a handoff on an
   existing task is title, description and acceptance (Code, `handoff.rs`). The latest checkpoint
   reaches an agent that calls `task_claim` or asks for a context packet itself; a grep of the prompt
   builders finds no place that adds it (Inferred from grep, not from a run).
5. **Owner interrupts are the real cost of a team.** Over the last 500 sessions: 204 blocked dialogs,
   89 answered by the owner, 23 answered automatically (15 Drive, 5 after untrusted reads, 3 by the
   command policy); the command policy escalated 185 and allowed 3 (live). Per-kind counts were not
   available to me, so why the policy decides so rarely is not known.
6. **Version skew.** The hub moves daily (98 pull requests in three days); the Mac host runs a build
   behind it, and a new host method is refused as `gate_denied` (live). `host_update` and a per-turn
   host version line exist (Notes) and the first install is manual.
7. **Hosts sleep.** 79 outages in the last 500 sessions, longest waits about 2 hours, median wait for
   an owner answer 45 seconds, p90 122 seconds (live). The outage and wake-when-back machinery is in
   place (Code); a long job on a laptop with the lid closed still stops.
8. **Duplicate work** is covered inside HQ (one holder per task lease, `owns` paths, worktrees,
   `external_id`; the handoff lock is per process, Code). It is not covered across a Claude project
   thread and an HQ helper working on the same thing: nothing connects them (Inferred).
9. **Cost of steering.** A driven helper wakes the chat model on each event. Measured: 52K input tokens
   per chat call, 69% cache hit, $0.0026 per call on the paid Haiku route (live). Small, and not the
   constraint.

### 3.3 A durable handoff record, from what exists

Do not add a table. Add a **finish step** that fills the records already there, and mark each line
with where it came from, so a reader can tell a fact from a claim.

At the end of every turn and at exit, for a session on a task, HQ writes:

- A checkpoint (`summary`, `next_step`, `open_questions`, `files`; the schema already caps them at
  2,000 characters and 50 files):
  - `files` and the change counts from git, taken by the host before and after the turn
    (`hq_host::TurnChanges`, already measured).
  - the branch and head commit as typed links (`task_link_add` kinds `branch`, `commit`), plus the pull
    request link when `harness_session_publish` made one.
  - the helper's own `report_done` summary where it called it, labelled "the helper said".
  - for a tool-less lane, which of the files named in the task's acceptance exist and their hashes
    (the acceptance of the sampled task named a report file).
- Nothing quoted from the screen.

Then:

- The resume packet (`task_claim`, `context_packet`) works for **any** next agent, including one
  started from a phone or another lane. Add the latest checkpoint and links to the first prompt of a
  handoff on an existing task, labelled as notes from an earlier session.
- The verifier gets an artifact to judge, so "inconclusive, artifact: none" stops being the default for
  code work, and the owner's review shows "branch X, 6 files, +120 -14, the helper said...".
- The reviewer lane (`purpose: review`, `review_run.rs`, `reviewer_enabled`) has a commit to check out.
  `alerts.rs` already names the commit in the finish note and `checkout::note_commit` records it, so
  for code work most of the plumbing is there.

Shared task state for parallel helpers is leases (one holder, takeover, heartbeats). It is enough.

### 3.4 Smaller changes that make the team steadier

- Mark a message delivered only after typing succeeds (claim with a short lease, then confirm). A
  duplicate is harmless because each delivery carries its own nonce.
- When a message expires or its recipient has exited, write one comment on the sender's thread saying
  so.
- `report_to_parent` prefers a stored `report_done` summary over screen text when the helper made one.
- Prefer a reporting-capable profile for a lane that otherwise has none (needs the owner's yes; 6.3).
- A "host behind the hub" Now item when a call comes back `gate_denied`, with the update button.
- Break the 185 escalated dialogs down by kind (the stats already count them), then allow the safe
  kinds the way `host_run` allows a workspace kind. Target: fewer than half the present 89 owner
  answers per 500 sessions.
- Not recommended: a priority or interrupt flag, JSON message bodies, token parity for every terminal
  agent, any second task store. The evidence does not call for them, and the owner has not asked.

## 4. Review and verify steps

Verify and review are the same decision seen from two ends. For code: reviewer lane at the helper's
recorded commit, then the local pass for a merged pull request with green required checks. For
documents and notes: the content hash and a named artifact. For anything else: the owner, once, from a
card that says what changed. Order of switch-on is in 6.1 item 3.

## 5. Scale

What stops HQ doing several times more work through itself, in the order it bites. Numbers are marked.

| Limit | Now | At 5 to 10 times the load | Mark |
|-------|-----|---------------------------|------|
| **Owner attention** | 811 in review; 89 dialogs answered per 500 sessions (about 0.18 per helper run) | 100 runs a day would be 18 interrupts and a review queue growing by 100. This binds first. | Live, estimate |
| **Lane allowances** | Claude 19% of the 5-hour window and 8% of the week; Copilot 9% of 50,000 premium requests; Antigravity 15% of its week; Codex 51% of its month at 27% elapsed, reading a day old | Codex runs out around day 16 at the present rate; Claude and Copilot have room for about 3 to 5 times; routing already moves work off a lane near its limit (Notes: `wave2-host-mastery`) | Live, estimate |
| **Parallel helpers on one Mac** | caps 8 driven, 3 started over MCP, 2 from chat, teams 8 live; the instance shows a driven cap of 100 | no CPU, memory or disk reading exists. A Rust helper needs its own `target/` (tens of GB per worktree, Notes in `CLAUDE.md`). Disk is the probable first wall. | Code; load not measured |
| **Merge and CI** | median open to merge 28 min, p90 95 min; CI median 21 min, Suite size 32 min; 57 merges on the busiest day (live, GitHub); 3 `startup_failure`, 5 cancelled in the last 100 runs | needs a merge queue or batching; threads cannot re-run failed jobs (403), generated-file conflicts and migration number clashes need hands; `hq-host/src/server.rs` sits at 1,499 of the 1,500-line cap, so new host code needs new files (Notes); a Mac runner no-show stalls the required Mac job | Live, Notes |
| **Long-running jobs** | longest helper lease about 13.7 h; `host_run` background keeps a pane 24 h and calls a host silent for 7 days lost; one coder job at a time | a laptop that sleeps is the weak point (64 h silent in 500 sessions); a job that must finish needs the host kept awake (`hq-host/src/awake.rs` exists) or a machine that does not sleep | Live, Code |
| **Context** | chat turn averages 52K input tokens, 69% cache hit; the phone sends about 62 KB fixed per real turn (Notes) | orchestrating many helpers by chat grows event traffic, not prompt size; the fold and the topic card hold history; the fixed phone prompt is the thing to guard (budget tests exist) | Live, Notes |
| **Money** | $0.21 in 7 days; projected month $3.40; no budget set (live) | at 10 times the calls on a paid model about $19 a week by the Haiku rate above; far below the lane subscriptions | Live, estimate |
| **Vault and database** | 889 notes; 199 migrations; registry 1,154 sessions; local embeddings 4,839 calls a week | SQLite and FTS5 handle 100 times this comfortably (estimate). Note quality, not note count, hurts first: half the notes unlinked | Live, estimate |

Read: more of everything is affordable. What does not scale is a human reading each result, and the
guard rails (merge, review, approvals) that still assume one change at a time.

## 6. Plan

### 6.1 Ranked

| # | Item | Why (evidence) | Effort | Risk | Overnight |
|---|------|----------------|--------|------|-----------|
| 1 | Run the private denylist scan on pull requests from this repository; rename the fixture (done here) | main red 4+ hours, found after merge (1.4) | XS | low | yes, with this pull request |
| 2 | Decide pull request 806 (checked, atomic config write) | top item of the 12-03 audit, open 5 days (1.2) | XS to decide, S to rebase | medium: it touches every config writer | review, then merge |
| 3 | The finish record (3.3) plus its use in a handoff on an existing task | 811 in review, inconclusive verdicts, empty task threads (2.1, 3.2) | M | low to medium: writes only, machine-authored | yes, one thread |
| 4 | Clear the review backlog on evidence: sweep plan (no model, no spend), then `reviewer_helpers` and enforce tier 0, `local_pass` with enforce for tier 1 (see section 7 for what the follow-up found) | 811 waiting; verification in shadow, `local_pass` off (live) | S | low: each step is a switch the owner approves; a sweep plan moves nothing | plan by the owner; switches need a yes |
| 5 | A reporting-capable profile for lanes with no session tools | most-used lane cannot report (3.2.1) | S | low; changes which mode a helper starts in | needs a yes |
| 6 | Message delivery honesty (3.4 first three bullets) | at-most-once, silent expiry (3.2.3) | S | low | yes |
| 7 | Dialog breakdown and safe-kind allow rules | 89 owner answers per 500 sessions, policy decides 3 of 188 (3.2.5) | S for the breakdown, M for rules | medium: widens what runs unattended | breakdown yes, rules after review |
| 8 | "Host behind the hub" item and an update offer | refused `desktop.look` on the live host (3.2.6) | S | low | yes |
| 9 | One Now-strip card for the review queue ("811 waiting, N pass on evidence") | 2.5 | S | low | after item 4 |
| 10 | First real numbers: fold recall with a real model, the scorecard baseline, peak parallel sessions and host load in `host_overview` | 2.4, section 5 gaps | S, on the Mac | none | owner runs the ignored test |
| 11 | Retention for stopped sessions and events older than 90 days | registry grows without pruning (1,154 rows; fine now) | S | low | later |
| 12 | Merge queue or batching, and a rule that two threads never touch the same capped file | merge throughput at 5 times (section 5) | M | medium | later |

### 6.2 What was left out on purpose

A second task or handoff store, a new messaging fabric, interrupt priority, JSON message payloads, a
bridge between Claude project threads and HQ tasks, GUI control of apps, and any digest generator (the
retired list in `CLAUDE.md`). Each would add a thing to carry before the existing records are filled.

### 6.3 Decisions only the owner can make

1. Approve the review-backlog switches in order: a sweep plan first (moves nothing), then
   `reviewer_helpers`, then enforce for tier 0. `local_pass` and `stale_pass: apply` do little on their
   own (section 7).
2. Allow the reporting-capable profiles for Antigravity and Cursor to be the default when HQ chooses
   the lane (changes the login mode and the quota the lane draws on).
3. Pull request 806: merge as it is, or ask for a review pass first.
4. Allow the denylist scan to run on pull requests from this repository (it reads the same secret).
5. Let HQ update the Mac host from chat (`host_update`), once, so the desk bridge works.
6. Spawned helpers stay unable to `host_send` into other sessions: confirm the refusal should stay.

### 6.4 Could start tonight, one thread each, files kept apart

- **A.** Item 3, the finish record: `hq-tools/src/harness_session` (mission, handoff prompt) and
  `hq-db/src/tasks`. Largest.
- **B.** Item 6, delivery honesty: `hq-db/src/tasks/messages.rs`, `hq-tools/src/a2a.rs`. Touches the
  same `harness_session` area as A, so it goes after A's first merge or in the same thread.
- **C.** Item 1 workflow change and item 8, the host-behind item: `.github/workflows/ci.yml`,
  `hq-tools/src/host_overview`, a Now item. Small.
- **D.** Item 7 breakdown, read-only: `hq-db/src/harness_sessions_registry` stats and
  `hq-tools/src/harness_session/stats.rs`.
- **E.** Item 10 on the Mac and item 4's sweep plan need the owner's machine or a yes, so not tonight
  unless approved.

Each of A to D must keep `cargo clippy ... -D warnings`, nextest, fmt and the web build green, and
needs a unit test that fails without the change. None of them is verifiable end to end from a cloud
session: the real check is a Mac run, so each thread should say "unit tested only" until then.

## 7. Follow-up findings (same day, after the owner approved the plan)

Marks as in the start of this file.

- **`local_pass` does nothing in shadow mode** (Code and `docs/TASK_VERIFICATION.md`: shadow records a
  verdict and moves nothing; a sweep applies only in `enforce`). The earlier advice to turn it on first
  was wrong. The order that works: sweep plan (reads only), `reviewer_helpers: true` (review by a helper
  on a lane with quota left, no dollar ceiling), enforce tier 0 once `hq verify rollout` says its
  conditions are met, `local_pass` with tier 1 enforce.
- **Sweeps are not an MCP or chat tool.** They run from `hq verify sweep plan|show|run|apply` or the
  tasks page queue panel (Code: `commands/verify.rs`). The "nothing to check" group sends tasks back to
  `to_do`: do not apply it to old client work that is really finished, shelve or complete those from the
  board instead.
- **The stale pass would do almost nothing.** `apply` returns an idle in-progress task to `to_do` unless
  it has open sub-tasks or a checkpoint (Code). Twelve of the thirteen stale tasks have open sub-tasks
  (live), so each is a decision for the owner (close, shelve, or resume), not a sweep.
- **An ACP helper cannot report unattended today.** Live check on the Mac: an `agy-acp` helper started
  under `research` (policy none, as designed) stopped at a dialog titled "MCP Tool hq_discover" before it
  could call `report_done`, and waited for the owner. Its tools are HQ's own session tools, so the
  default policies should allow them without a question. Also Code: an ACP session has no resume
  (`harness_session/control.rs`), so switching a lane to ACP gives up resume. Making ACP the default is
  therefore conditional: allow HQ's own session tools in the policies first, then route.
- **PR 806 was brought onto main.** Its branch has unrelated history with main, so the diff was applied
  as a patch; two conflicts were resolved in `config/mod.rs` (the topics default-dropping save and the
  safe write now compose). `hq-core` tests pass (444 unit plus the two writer round trips); the `hq-cli`
  changes are checked by CI. `config_edit` and the pairing writer keep their own temp-and-rename path.
- **Merge queue.** A real incident supports it: pull requests 977 and 981 each passed alone and broke
  `main` together (Notes). At 57 merges a day and a 21-minute CI, a serial queue tops out near 68 a day,
  so it needs batching, and the required macOS job must stop stalling on a missing runner first
  (Notes: `main-alarm`). It also needs `merge_group` triggers in the workflows. Not done: it is a
  repository setting only the owner can turn on, and it should wait for the runner fix.
- **Spawned helpers stay unable to `host_send`.** Recorded as the plan's default; nothing to build.
