# How HQ delivers an epic, end to end (2026-12-18)

The owner's ask: say it once, and HQ maps the initiative into an epic of delivery slices, hands each to
a helper by lane, reviews it independently, publishes, watches CI, fixes, asks for the merge, starts
the next slice and checks the result in a real browser, with the owner pinged only for what only they can
decide. This note maps what exists, where work stops today, and what to build in what order. It adds
no new concept: an epic is an initiative, a slice is a task, a dependency is a task wait, evidence is
a typed link or checkpoint, and a topic is where the epic's one running summary lives.

## 1. What exists, in order

| Step | State it leaves | Who acts | Code |
|---|---|---|---|
| Slice is ready | task `to_do`, nothing it waits on is open | deterministic | `slots::ready_tasks`, `t::next_tasks` |
| Builder starts on `hq/<task>` | task `in_progress`, session driven | deterministic (a job card or a granted repo) | `pipeline::start_task`, `builder_args` |
| Builder says done (`report_done`) or exits clean with a commit | `report_done` stored, finish record: checkpoint, `commit` link | helper, then deterministic | `finish_record.rs`, `pipeline::route` |
| Independent review on a detached worktree | `pipeline_review_started` on the builder | deterministic spawn, helper reviews, lane by allowance and code | `builder_done`, `reviewer-routing` |
| Verdict | pass: publish. Changes: fix round (2 at most), then park | deterministic parse | `parse_verdict`, `step` |
| Publish | branch pushed, PR opened, `pr` link, task `ready_for_review` | host, deterministic, retried, owner waits poll 24 h | `pipeline/publish.rs` |
| PR watch | CI state per PR | deterministic poll | `pr_watch` |
| CI red | real failure: fix builder on the PR branch (2 rounds, same-failure stop, red-main stop); infra flake: re-run twice; conflict: one rebase helper | deterministic guards, helper does the work | `pipeline/ci_fix.rs` |
| CI green | merge card to the owner, no model turn | deterministic | `green-merge-card` |
| Merge | owner taps the card | owner | `pr_merge` |

Parking is the only owner ping the pipeline raises by itself: one notice, task `blocked`, commits stay
on the branch. Everything else is one digest line per pass.

## 2. What the real ledger showed (Mac HQ, HQ-BROWSER-003, 2026-12-17)

Read from the task's comments, links and the three sessions' event logs.

- Builder 1 (16:41 to 17:37). The helper could not reach HQ's MCP, so it never called `report_done`.
  It finished a turn four times over the next hour. The chat's model recorded the report itself at 17:37 and
  stopped the helper seconds later. No `pipeline_*` event exists on the session.
- Reviewer (18:30). Started by the chat's model, not by the pipeline. Its verdict reached the pipeline
  as an advisory (`pipeline_advisory_woken`), so the chat was told and nobody published.
- Builder 2, the fix round (18:55 to 19:15). It did call `report_done` (19:14:32). The chat's turn
  stopped it at 19:15:01, 26 seconds later. Again no `pipeline_*` event. This is the "closed, committed,
  not pushed, worktree removed" close note the owner quoted.
- The task ended with two `commit` links and no `pr` link. Nothing was left that would start a review.
- The second quoted case (PROFESSIONAL-NATIVE-ADVISOR... 005) has the same shape, plus a worktree kept
  because removal was denied.

## 3. Where work stops (each verified in code unless marked)

1. **A stopped builder is invisible to the pipeline.** `route` needs `drive` on, or an `exited` status
   with Drive on until close. A chat turn that stops the helper makes it `stopped`, switches Drive off
   (guard: session ended) and the wake is gone. The pipeline has no way to find such work again.
   Fixed in this change (section 5, slice A).
2. **Publish needs a live worktree.** `harness_session_publish` refuses a session whose checkout is
   removed. Stopping a clean helper removes it. So even a review that did run could not publish.
   Fixed in this change (slice A).
3. **A helper that cannot call HQ never reports.** Tool-less lanes and a helper whose MCP dropped finish
   turns forever; a finished turn without `report_done` is "work in progress". Open (slice B).
4. **Unverified items are prose.** The helper's `unsure` list and "Unverified: ..." lines reach a comment
   and nothing else. The reviewer was not told. The reviewer now is (slice A); turning unsettled items
   into follow-up work is slice D (`pipeline/followups.rs`).
5. **Nothing happens on merge.** `pr_watch` sees `merged`, but I found no code in the pipeline or
   `pr_watch` that completes the task, records a checkpoint or starts the next slice. Task completion
   is the verifier (shadow mode on the Mac) or the owner. Slots refill only when a pipeline step frees one
   (publish or park), and only under a job card. Fixed in slice C (`pipeline/merged.rs`).
6. **No epic object above the task.** Initiatives and task waits exist, but nothing turns "build X" into
   an initiative with slices, lanes, acceptance and waits. The chat's model does it by hand each time.
   Open (slice E).
7. **No final verification step.** A browser or e2e check is something the model may or may not run. Open
   (slice F).
8. **Grant dependency (not verified on the Mac).** Every automatic step needs the repository to be
   granted (`repo:` standing rule or `github_write.repos`) or a job card. If HQ's own repository is not
   granted on the owner's Mac, the pipeline, including slice A, does nothing there and the chat is told in
   the old way. This is the first thing to check after install.

## 4. The target flow

```
ask ──► epic plan ──► slice ready ──► build ──► review ──► publish ──► CI ──► merge ──► next slice
 │        (1 model     (deps open?)    (helper)  (other     (host)     │ red:     │         │
 │         turn, 1                                lane)                 │ fix≤2    │         ▼
 │         card)                          fix ≤2 ◄── changes            │ rebase 1 │     last slice
 │                                                                      ▼          ▼         │
 │                                                                    park ──► one ping       ▼
 └──────────────────────────────────────────────────────────────────────────────────────  verify (browser lane)
                                                                                              │ fail: 1 fix slice
                                                                                              ▼
                                                                                      epic done, one summary
```

### States and who acts

Slice states are the existing task statuses plus events on sessions: `to_do` (ready), `in_progress`
(building, fixing), `ready_for_review` (published, watched or waiting for the merge), `blocked`
(parked, one ping), `complete` (merged and verified). Every transition leaves a session event or a
checkpoint so a restart or a second pass never repeats a step. Rule for every new step: **decide from
durable state, not from a wake.** A wake is a hint; the database and the repository are the truth.

| Decision | Deterministic Rust | Model |
|---|---|---|
| Is a slice ready, which lane, which branch, cap and queue | yes | no |
| Is the work finished and unpublished | yes (git and ledger) | no |
| Does the work meet the acceptance criteria | no | reviewer helper, other lane |
| Is a CI failure real, same as last time, already red on main | yes | no |
| How to fix a failure or a finding | no | builder helper |
| Plan an epic from a sentence | no | one chat turn |
| What went wrong, in plain words, when parked | template first | chat only if the owner asks |

### Ping policy (the owner only, only when they are the only one who can act)

1. **The epic plan**, once, as one card: slices, lanes, what each will touch. Skipped for a one-slice
   ask. Approving it is the single "go".
2. **A merge**, one card per PR, already how it works. Optional later: an opt-in per repository
   "merge on green" for PRs whose review passed, CI is green and no path in the flagged list changed.
3. **A park** that only the owner can clear: a login, a permission denied, a credential, a decision between
   two designs, a cap reached.
4. **The epic is done**, one summary with the links and evidence, replacing a message per slice.

Never a ping for: a review starting, a fix round, a publish retry, a CI flake re-run, a slice merging
while another slice is ready. These are digest lines and, for an epic, lines in its one topic card.
Pings share the existing daily nudge budget (`value_items::emit`) so the epic cannot crowd it out.

### Token budget per step

Only three steps use HQ's own model: planning (one turn, plan card), a parked-task explanation when
The owner asks, and the summary if the template is not enough. Everything else is Rust and helper lanes
on their own allowances. A slice that goes straight through costs HQ zero model turns. The existing
caps stay: 2 review-fix rounds, 2 CI-fix rounds, 1 rebase, 5 publish tries, 24 h owner waits, 5 chain
turns, 48 driver turns a day per session.

### Failure and park rules (all with caps)

Cap reached, same failure twice, main already red, an unreadable verdict, a worktree that cannot be
made, a publish refusal about the work: park once, say why in one line, keep the branch. Transient
host trouble retries on a growing delay and never parks early. A parked slice does not block the other
slices of the epic unless one waits on it.

### How epics, slices, tasks, topics and links connect

- Epic = initiative. Slice = task in it, with acceptance criteria, an optional lane tag and waits on the
  slices it needs. A slice that needs splitting gets child tasks (`parent_task_id`).
- Evidence = typed links on the slice: `commit`, `pr`, a `vault_note` for the verification report and
  screenshots. Progress = checkpoints written by the finish record (git facts, labelled by source).
- Where it is read = the topic for the initiative. One card there is updated in place with the slice
  table (state, PR, CI), so the owner reads one place instead of the chat.
- Handoff between helpers = the checkpoint and links already given to the next helper's first prompt.

### Browser verification as a step

The last slice of a UI-visible epic is a `verify` task, not a model habit. It runs on the Mac host's
e2e lane (`hq-host` e2e lanes, the `e2e` tool, later the HQ-BROWSER Chrome extension and Ekyuma) against
the merged build or the PR branch, with Tier A and B actions (read, click, type into test fields, console
and network errors, screenshots). Tier 2 actions (grants, uploads, sensitive steps) stay owner cards and
Tier 3 stays blocked, so the lane uses test data only. Output: a vault note with steps, screenshots and
pass or fail per acceptance line, linked to the epic's last slice. A failure makes one fix slice
(cap 1) and a re-run; still failing: one ping with the evidence. The extension's tasks (HQ-BROWSER-003
onward) are themselves the first epic to run through this flow once slices A to C land.

## 5. Build plan, ranked

| Slice | What | Why this order | Status |
|---|---|---|---|
| A | Closed builder with unpublished commits is swept into review; publish remakes a removed worktree; reviewer is told the unverified list | It is the stall the owner named; everything after it assumes work is not lost | In PR, unit tested |
| B | Finish by evidence: a builder that finished a turn with a clean worktree and a commit, and has not reported after the usual pings, is treated as done. Covers tool-less lanes and a dropped MCP | Builder 1 above is this case | Open |
| C | Merge closes the loop: a watched PR seen `merged` completes its task and the next ready slice starts under the active job card and its caps; without a card the digest only names what is ready; the last slice says the initiative is complete | Without it an epic stops after its first slice | In PR, unit tested. A repo grant alone does not start work by itself: that stays behind the job card |
| D | Unverified becomes work: a criterion the reviewer marks `unclear` gets one fix round, then the pull request goes out naming the open points and each (cap 3) becomes a follow-up task under the slice that waits on it, so it starts after the merge (`pipeline/followups.rs`). A follow-up never files follow-ups | the owner's quoted "unverified" lines end up as work, not prose, and an unverifiable point no longer burns two fix rounds and a park | In PR, unit tested |
| E | `epic_plan` (`hq-tools/src/epic_plan.rs`): one chat call files an initiative with 1 to 8 slices, acceptance lines, lanes and waits, and returns the plan table. It starts nothing: the owner's job card is still the one yes before helpers run (the card does not list the slices yet, see techdebt `epic-plan-card-does-not-list-slices`). A tainted chat, a helper or a connector cannot file a plan. `show` reads an epic back | The "ask once" front door; needs A to C to be safe | In PR, unit tested |
| F | `verify` slice on the browser lane with evidence note and one-fix cap | Needs the Chrome extension tasks merged and Mac runs | Open |
| G | One summary when the last slice merges: the epic's name and every slice with its pull request, as one message (`pipeline/merged.rs`). Opt-in merge on green is not built: the merge card stays the owner's | Polish once the flow runs on its own | Summary in PR, unit tested; opt-in merge open |

## 6. Overlap with the other overnight threads

Slice A touches `session_driver/pipeline/` (a new file and two small edits), one query in
`hq-db`, and the publish tool's worktree step. It does not touch lane choice (`choose.rs`), the task or
topic schema, the nudge code or any UI. Slices C and E will touch the tasks area, so they go through
the coordinator first. Ping policy must be shared with the proactive-help thread's budget.

## 7. What is tested, and what needs the Mac

Unit tested: the sweep decisions (take once, remote already has it, PR exists, owner switched Drive off,
task finished, computer cannot say), the candidate query (newest builder on a branch only, grace
period), publish remaking a removed worktree before it publishes, and the unverified list in the review
prompt. Needs the Mac: a real `git rev-list` through the host, a real `worktree add` on a removed branch,
a real review and publish after a chat-stopped helper, and the repository grant (item 8 in section 3).
