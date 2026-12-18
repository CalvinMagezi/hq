# Daily briefs: morning, midday and evening, with no model

Status: design, 2026-12-17. Written from reading the code on `main` at `30c9e89` plus the open
patch from the proactive session (`proactive/morning-report-wip-2026-12-17.patch`) and PRs 1324
and 1330 as they stand today. Nothing here is built until a section says so.

## 1. The ask, in one paragraph

Three times a day, in the owner's own time (Kampala), HQ says one short thing without being asked.
Morning: what we can look at today. Midday: what is moving. Evening: what got done, what is still
open, and what could run overnight or start tomorrow. It must cost almost nothing to run, say
nothing at all when there is nothing to say (new install, empty vault, nothing new), and show up as
one clean card with large one-tap actions: Got it, Kick off, Snooze, Skip.

## 2. Recommendation in five lines

1. **Zero model calls.** The brief is assembled in Rust from tables HQ already keeps. A model adds
   wording, not facts, and every title it would see leaves the device. Wording comes from a fixed
   catalog, as quiet-autonomy principle 8 already says ("no model writes or rewrites nudge text").
   A polish seam is described in section 7 and is not built.
2. **Replace the old `daily-brief` task, do not add a fourth producer.** One daemon task `briefs`,
   waking every five minutes, builds a slot only when its time has come and the slot is not built.
3. **Quiet by rules, counted.** Eight named reasons for staying silent. Every held brief is one
   `nudge_ledger` row with its reason, so a quiet day can be told from a broken one.
4. **One stored brief per slot, one card.** A `briefs` table holds the structured content. The
   inbox item is only a pointer. Apps fetch the brief and draw the same card.
5. **Kick off goes through the front door.** The tap sends an owner message naming task ids only,
   built by the server and sent by the app on the ordinary chat path. The job card, the spawn caps,
   the envelope and the approval card all apply exactly as if the owner had typed it. No brief ever
   starts a helper by itself.

## 3. What exists today (traced)

| Piece | Where | What it gives the briefs | Limit found |
|---|---|---|---|
| Old daily brief | `hq-cli/.../tasks_periodic/daily_brief.rs`, task `daily-brief` (6 h interval) | One `Fyi` card a day, lane next steps | Silent unless focus lanes were set. Source `daily_brief` is in `DEVICE_ONLY_SOURCES`, so it is counted in the shared three a day |
| Proactive patch (not pushed) | `/mnt/project-files/proactive/morning-report-wip-2026-12-17.patch` | `Facts`, `gather`, `fact_lines`: helpers finished or failed in 24 h, requests and tasks waiting, paused helpers, silent computers. `fleet_digest::counts_between` | Morning only, one card, plain text body |
| Nudge budget | `hq_core::types::NUDGE_DAILY_CAP = 3`, `hq_db::value_items::emit` | One daily cap across every housekeeping source | Three briefs a day would use all of it and starve disk, lane-quota and fleet notices |
| PR 1330 (open) | `fair-nudge-budget` | Tips share one slot. `BACK_OFF_SOURCES` (includes `daily_brief`) stop after three unread items for 14 days. Held items are counted by reason | Back-off keys on "unread". A brief is read by acting on it, so the briefs keep their own streak rule (section 6) |
| Nudge ledger | `hq_db::nudge_ledger` (`shown`, `withheld`, `expired`, `answered`, with `rule`) | Where held and shown briefs are counted | Not yet read by `hq usage` |
| Now strip | `hq-web/src/now_api.rs`, `hq-tools/src/capabilities/now.rs`, `NowStrip.tsx`, `NowSlot.kt` | Ranked pills for due, waiting, matters, backup, quiet topic, finished helper, review queue; per-item answer memory | A tap sends a prompt. Its signals are the same ones the brief reads, so a live brief hides the pills it would repeat |
| Inbox items | `ValueItem`, `value_items::emit`, `inbox_prefs::Topic::of_source`, `notifications_api` answer route with `before_answer` hooks (`handoff_api`) | Dedup key per slot per day, TTL, state, device-only rule (`web_push::wants` skips them), answer hooks | An item has a title and a body only. No structure, so the brief needs its own table |
| Owner prefs | `hq_db::owner_prefs` (`owner.timezone`, `notify.quiet_hours`, `wall_clock`) | Kampala clock, quiet hours | Keys are a closed list, new ones are added to `KNOWN` and `valid` |
| Settings cards | `docs/SETTINGS_CARDS.md`, `hq-web/src/settings_cards/`, the Switches card already has `daemon.daily_brief` | Where times and switches live | New `Card::Briefs` needs a module and a doc row |
| Task facts | `hq_db::tasks::{owner_due, waiting_on_owner, review_queue, next_tasks}`, `tasks::origin::is_origin_tainted`, `briefing()` | Due, waiting, review, ready work, taint | `next_tasks` is the safe "ready, no open dependency" query |
| Helper facts | `settle::awaiting_decision`, `fleet_digest`, finish records (`harness_session/finish_record.rs`), `helper_pauses`, `host_outages` | What finished, what is stuck | Finish record text is the helper's own words: shown quoted, never sent anywhere |
| PR watch | `hq_db::pr_watches::watching` and wake results | What CI settled | Names repo and number only |
| Topics | `topics::quiet::quiet_topics`, `topics::summary::valid`, `trust::model_name` | A topic that went quiet with open work, its one-line summary | Only untainted summaries are shown |
| Lane quotas | `lane_quota_samples::latest_per_lane`, `docs/LANE_QUOTAS.md` | Stored readings with age, warn and block flags, projected pace | Unknown is never zero |
| Envelope and job card | `docs/security/JOB_CARDS.md`, `JOB_ENVELOPES.md`, `job_card` tool, `OwnerApproval::raise_parked` | The only way helpers start under limits | Owner-typed turns only, which is why kickoff goes through chat |
| Background model | PR 1324 (open) `LlmRouter::from_env_for(Some(BackgroundWork::Background))` | The cheap route a polish call would take | Not needed by this design |
| Spend view | `hq usage` (`hq-cli/.../usage.rs`) | Where brief counts are shown | Needs a "Briefs" block |

## 4. Design

### 4.1 Schedule

- Three slots, owner-local: morning 07:30, midday 12:30, evening 18:30 by default. Each slot can
  be moved or turned off. The master switch is the existing `daemon.daily_brief`.
- The clock is `owner_prefs::wall_clock`, which uses `owner.timezone` (set it to `Africa/Kampala`
  once). Without it, the server's own zone, and the Briefs card says so in one line.
- One daemon task `briefs`, interval 5 minutes. A pass reads the clock and two prefs. It touches
  the database for signals only when a slot is due, so the idle cost is a few microseconds.
- A slot is **due** from its time until three hours after it, once per owner-local day. A daemon
  that was down at 07:30 still builds the morning brief at 08:10, and not at 11:00. The next
  slot's own window then takes over.
- Quiet hours (`notify.quiet_hours`) do not stop a build, because a card in the inbox makes no
  noise. They stop the notice (4.7). A slot time that falls inside quiet hours shows one warning
  line on the Briefs card.

### 4.2 Signals, gathered once per due slot

All reads are SQL on the device, each capped, none reads message text, none uses a model.

| Signal | Source | Cap |
|---|---|---|
| Needs you: requests, tasks waiting on the owner, review queue | `inbox_clear::review`, `tasks::waiting_on_owner`, `tasks::review_queue` | 3 listed, the rest as a count |
| Due and overdue | `tasks::owner_due` (today, tomorrow in the evening, 14 days back) | 3 listed |
| Helpers: finished, ready to check, failed, running | `fleet_digest::counts_between`, `settle::awaiting_decision` | counts, 3 listed |
| Done today | `tasks::briefing` completed groups, finish records since the slot start | 4 lines |
| Stuck | `helper_pauses::open`, `host_outages::list` (silent over 30 min) | 2 listed |
| Lane next steps | `focus_lanes::list` and `next_step_for_lane` (code from the old brief) | 2 listed |
| Quiet topic | `topics::quiet::quiet_topics` plus a valid untainted summary | 1 listed |
| CI settled | `pr_watches` ended since the slot start | 3 listed |
| Allowance | `lane_quota_samples::latest_per_lane` | 1 line, only when a lane is at or over warn, or for the overnight gate |
| Carry | the previous evening's "tomorrow" picks, held in `briefs.carry` | 3 listed |

### 4.3 Content per slot

| Slot | Title | Sections, in order. Each appears only if it has content |
|---|---|---|
| Morning | "Today" | Needs you, Due today, Finished while you were away, Stuck, Next steps (lanes), Carried from yesterday, A topic that went quiet |
| Midday | "Moving" | Only what changed since the last brief that was shown: new needs-you, helpers finished or stuck, CI settled, tasks done, allowance crossed warn |
| Evening | "Today in review" | Done today, Still open (needs you, in flight), Tonight or tomorrow (suggestions, 4.5) |

Wording is a fixed catalog with counts, for example "3 helpers finished, 2 ready to check" and
"Waiting on you: 2 requests, the oldest 3 days" (the patch's `fact_lines` wording is kept). Task
titles are shown on the card, on the device, as they are in the Tasks screen. A task whose title
may have come from outside text (`origin_tainted`) is shown as its id with the tag "from outside
text" and is never offered as a kickoff.

### 4.4 When to say nothing

Evaluated in this order, the first hit wins. Every hit except `off`, `cap` and `late` writes one `nudge_ledger` row, outcome
`withheld`, source `brief`, rule as named (those three repeat every pass and are not news). Nothing else happens: no item, no notice, no push.

| Rule name | Condition | Why |
|---|---|---|
| `off` | master switch or slot switch is off | The owner said so |
| `empty` | every section is empty (new install, empty vault, no tasks, no helpers, no topics) | Never a blank card |
| `back_off` | the last three briefs were never opened or answered (state stayed `new`) | Away or not reading: only a morning probe every 14 days after that. Any tap on any brief resets it |
| `nothing_new` | midday or evening, and every item is already in the last shown brief with the same id and count | Repeating a card is spam |
| `no_change_since_last` | morning, same signature as the last shown brief and that brief is still unanswered and under 20 h old | Do not stack a copy |
| `cap` | more briefs than enabled slots today, or the brief for this slot exists | Idempotent restarts |
| `snoozed` | the owner snoozed this day's slot | Their word |
| `late` | the slot's three hour window passed | Stale content is worse than none |

A single quiet "Nothing needs you today" line exists only if the owner turns on `briefs.say_nothing`
(default off). It is an inbox card with no notice.

The **notice** (4.7) is a second, narrower decision: a brief that exists but has nothing to act on
(only "Done today", or "2 helpers running") lands as a card and raises no notice.

### 4.5 Overnight and tomorrow suggestions

Only the evening brief offers them, at most three, each its own row. A task qualifies only if all
of these hold; the server re-checks every one at tap time:

1. `next_tasks` returns it: to do, every dependency done, nobody holds it, not assigned to the owner.
2. Not `origin_tainted`, not waiting on the owner, no open question.
3. At least one connected computer that runs helpers is reachable (`host_outages` empty for it,
   `helper_status::any_installed`).
4. Allowance: if lane readings exist, at least one lane is below its warn percent and not stale for
   more than six hours. If none exist (quota off or unreadable), no claim is made about allowance.
   A lane at or past block percent never counts.
5. Fewer than the default job-card helper cap (3) already running.

Each row says what it is in the task's own id and title, and carries two choices: **Start tonight**
(kickoff) and **Tomorrow morning** (adds it to `briefs.carry`, so it leads the next morning brief
with a Start button). There is no hidden scheduler and nothing runs at 07:30 by itself. A third
choice, a dismiss cross, keeps that task out of suggestions for three days.

### 4.6 Card spec (phone, web, desktop)

Desktop is the web app in the Tauri shell, so web and desktop are one build. The card follows the
approval card standard of PRs 1292 and 1298: the closed card has a headline and the primary
action, and everything else is inside.

**Closed (one line of headline, one line of facts, one big button):**

```
Today · 07:30                                   ▾
3 need you, 2 due, 4 helpers finished
[ Got it ]                      (or [ Kick off 2 ])
```

- Headline is the slot title and the time. The facts line is at most three counts, biggest first.
- Primary button: `Kick off N` on the evening brief with suggestions, else `Got it`. It is at
  least 48 dp tall on the phone and sits on the closed card.
- The whole card opens on tap. Reduced motion respected. No dash characters in any string.

**Open:**

- Sections as in 4.3, each a header and up to three rows. A row is one line: the thing, and a quiet
  right-aligned action. Rows are individually tappable: a needs-you row opens that request or task,
  a finished-helper row opens its review, a topic row opens the topic, a suggestion row has **Start**
  and a cross.
- "More" beside a count (for example "+4 more") opens the Inbox or Tasks screen on that filter.
- Footer, three equal buttons: **Got it**, **Snooze** (a short list: 2 hours, this evening, tomorrow
  morning), **Skip today** (skips the rest of today's briefs).
- Fixed note when relevant: "Nothing starts until you allow it in the chat." under Kick off.

**After a tap:**

| Action | Result | Undo |
|---|---|---|
| Got it | Card collapses to "Done". Inbox item answered (engaged). Streak resets | 8 second Undo, then at any time within the day |
| Kick off | The app sends the server-built message in the main chat (ids only). Card shows "Sent to chat, open it". The job card appears there, per the approval card standard | The job card's own Undo, Stop everything, `job_card end`. The brief does not hide that |
| Start (one row) | Same, for one id | Same |
| Snooze | Card hides, returns at the chosen time, once | Undo |
| Skip today | Card hides, rest of today's slots become `snoozed` | Undo |
| Cross on a suggestion | Row hides, task stays out of suggestions three days | Undo |

**No dead ends.** A brief older than its day shows "From yesterday. Open today's" with a button, not
an error. A suggestion that changed since the brief shows "Changed. Look again" and the server
returns the new state. A kickoff with no computer or no allowance says which, and offers
"Open Helpers". The state never stays pending forever: a card expires at midnight owner-local.

### 4.7 Notices, push and the cap

- **Never a web push.** The source is device-only (`is_device_only`), because titles must not cross
  a push service. This is already how `daily_brief` works and stays so.
- A **notice** is a phone notice (the silent Updates channel, `AlertPoster`) or the in-app dot on
  web. It is raised only when the brief is actionable: something needs you, something is due, or
  there is a suggestion. Its words are catalog text with counts: "Your morning brief: 3 things".
  No titles. Quiet hours hold it. At most two notices a day.
- **The cap.** The briefs get their own budget: at most one brief per enabled slot, three in all,
  and two notices. They do **not** draw on the shared three housekeeping slots
  (`NUDGE_DAILY_CAP`), because three briefs would take every one of them. Everything else keeps the
  shared cap and the tip share from PR 1330 unchanged. A new source `brief` is device-only, is
  excluded from `is_budgeted_source`, and a test pins that it is exempt and that nothing else is.
  This is the one point where I did not follow "respect the daily nudge cap" literally, and it is
  the first decision in section 9.

### 4.8 Settings

One card `briefs` (`settings_show`, also linked from the Switches card row "Daily briefs"). All rows
write `owner_prefs` (no config file edit):

| Row | Key | Choices | Default |
|---|---|---|---|
| Daily briefs | `daemon.daily_brief` (existing) | on, off | on |
| Morning | `briefs.morning` | off, 06:30, 07:00, 07:30, 08:00, 09:00 | 07:30 |
| Midday | `briefs.midday` | off, 12:00, 12:30, 13:00 | 12:30 |
| Evening | `briefs.evening` | off, 17:30, 18:00, 18:30, 19:00, 20:00 | 18:30 |
| Suggest overnight work | `briefs.suggest_work` | on, off | on |
| Say "nothing today" | `briefs.say_nothing` | on, off | off |

Quiet hours stay where they are (Notifications card). The card names the zone and warns when it is
unset. `hq` chat can set any row by saying so, through the card, as every settings card works.

### 4.9 Storage and routes

New table `briefs` (next free migration number from `scripts/next-migration-number.sh`):

```
id TEXT PK, day TEXT, slot TEXT, built_at INTEGER, signature TEXT, payload TEXT (JSON, at most 4 KB),
state TEXT CHECK in ('new','acked','snoozed','skipped','expired'), snooze_until INTEGER,
item_id TEXT, acted_at INTEGER, notified INTEGER,  UNIQUE(day, slot)
```

`briefs.carry` is a small `owner_prefs`-style list in the same migration (`brief_carry`, task id and
day, pruned after two days).

Routes (owner session only, never the MCP gateway, a source-scan test as `handoff_api` has):

| Route | Does |
|---|---|
| `GET /api/briefs/current` | The live brief (newest not expired, not snoozed), or `null` |
| `POST /api/briefs/{id}/ack` | Got it |
| `POST /api/briefs/{id}/snooze` `{until}` | Snooze |
| `POST /api/briefs/{id}/skip` | Skip today |
| `POST /api/briefs/{id}/undo` | Restores the state from before the last action |
| `POST /api/briefs/{id}/kickoff` `{ids}` | Re-checks 4.5, returns `{prompt, ids}` or `{refused: reason}`. The prompt is a fixed template with ids only |
| `POST /api/briefs/{id}/suggestion` `{task, action}` | `defer` (tomorrow morning), `dismiss` (off for three days) or `restore` (undo either) for one overnight row |

The inbox item for a brief: source `brief`, kind `Fyi`, dedup key `brief-<day>-<slot>`, TTL to owner
midnight, `link` `brief:<id>`. Answering the item (the existing inbox answer route) acknowledges
the brief through a `before_answer` hook, so the inbox and the card never disagree.

### 4.10 Cost and visibility

Model calls: **0**. Recorded anyway so it stays true:

- `nudge_ledger` rows: `shown` and `withheld` with the rule, source `brief`.
- `hq usage` gets a "Briefs, last 30 days" block: built, shown, held by reason, acted on, model
  calls (0), average payload bytes, average build time. `hq adoption` already prints held counts.
- If a model call is ever added, it goes through the router with origin `brief`, so `hq usage
  --by origin` shows it beside everything else.

Rust-side size caps: payload at most 4 KB, 14 rows, 90 characters a row. A build reads at most about
60 rows from SQLite and should finish in under 50 ms.

## 5. How this answers the five asks

1. **Token cheap.** No model, fixed wording, SQL only, capped reads, a signature so an unchanged
   state builds nothing, and counted.
2. **Quiet.** Section 4.4: eight named reasons, no blank card, no push, an optional "nothing today"
   line that is off.
3. **Dynamic.** A section exists only if it has content. Suggestions exist only with ready work,
   a reachable computer and allowance. A new install says nothing until there is something real.
4. **UI.** One card, one big button, rows individually tappable, Undo, no dead end.
5. **Settings.** One card, times and switches, prefs not files.

## 6. Interaction with the nudge work

- PR 1330 is open and edits `value_bus.rs`, `value_items.rs`, `nudge_ledger.rs`. The briefs source
  and exemption go in after it merges. The first slices (types, assembler, table) touch none of
  those files.
- The old source `daily_brief` stops being produced. It stays in the source lists so old items
  still group correctly. Its `BACK_OFF_SOURCES` entry becomes dead and is removed in the cleanup.
- Back-off for briefs is the `back_off` rule in 4.4, from `briefs.state`, so it does not depend on
  how "read" is measured for other items.
- The proactive session's patch is the fact layer. Its `gather` and `fact_lines` move into
  `hq_tools::briefs::signals` with its eight tests, and `daily_brief.rs` is deleted in the daemon
  slice.
- `routine` (PR 1004) is not used: it makes a model turn per run, which is what this avoids.

## 7. Model polish, not built

If the owner ever wants softer wording: one call per brief on the background route
(`BackgroundWork::Background`, PR 1324), input at most 700 tokens of counts and catalog phrases
(no titles), output at most 120 tokens, at most three a day, skipped when the signature is
unchanged, recorded under origin `brief`. At about 6.7 credits a neon call that is 20 credits a day
for a card that already reads fine, against about 560 automatic turns a day today. I recommend
never building it. A switch `briefs.polish` would be the seam.

## 8. Build slices

| Slice | Contents | Touches | Tested how |
|---|---|---|---|
| S1 | `hq_core::briefs` types, `hq_tools::briefs` (signals, rules, assemble), `briefs` and `brief_carry` migration, layer entry | hq-core, hq-tools, hq-db | Unit: every rule in 4.4, empty and new-install, caps and size, 5 and 20 and 200 tasks, tainted title, signature stability |
| S2 | Daemon task `briefs` replacing `daily-brief`, prefs keys, source `brief`, own budget, item emit, ledger, `hq usage` block, docs `docs/BRIEFS.md`, changelog | hq-cli, hq-core, hq-db | Unit with fake clock: Kampala slots, late window, restart idempotent, quiet hours, back-off, budget exemption pinned |
| S3 | Routes in 4.9 and the inbox `before_answer` hook | hq-web | Unit and route tests: auth, undo, kickoff re-check, stale brief, source scan |
| S4 | Web card (chat idle slot, inbox), Now strip yields to a live brief, settings card `briefs` | apps/hq-web, hq-web | vitest with mocked API, `bun run build` |
| S5 | Android card, inbox row, notice words, settings renderer | apps/android | Compiled in CI only. Waits for the owner's card tap. Batched with other Android work |

S1 to S4 can merge on green CI. Nothing in S1 to S4 can be seen on a real phone or Mac until a
release is installed.

## 9. Decisions for the owner (recommended default applied unless the owner says otherwise)

1. **Briefs exempt from the shared three-a-day nudge cap, with their own cap of three.**
   Recommended. The alternative starves the notices that matter (disk, lanes, silent computer).
2. **No model call, ever, by default.** Recommended. Polish stays a documented seam.
3. **Kickoff is one tap to send, then Allow on the job card the chat shows.** Recommended for now,
   because a brief cannot raise a job card by itself without a repository, branch and computer for
   each task. A later slice could raise the job card directly (the green-merge-card pattern) for
   tasks that name a repository.
4. **Defaults 07:30, 12:30, 18:30, all three on.** Midday is the one most likely to stay silent by
   rule.

## 10. Not built, on purpose

Voice or spoken briefs, a weekly brief (the weekly digests already exist), any model wording,
scheduled "start at 07:00" runs, anything that writes a note or a memory, a brief for anyone but
the owner.
