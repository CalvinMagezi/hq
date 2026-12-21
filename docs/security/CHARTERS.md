# Charters

One yes up front for a piece of work, instead of a yes at every step. A charter generalises the job
card (`docs/security/JOB_CARDS.md`): it names a goal, what done looks like, what the work may reach,
which kinds of step need no further yes, how the allowance is spent, and when it ends. Design brief:
vault note `Proactive-Daemon-Heartbeat-Approvals-Ask-Design-2026-12-19`, sections 6 and 9 (W5).

The shortest way to say it: **a charter takes the per-step ask away inside its scope, and nothing
else.** The floor below never moves.

## What a charter is

`charter` (`action: start`) shows one approval card with:

- the **goal** (one plain sentence) and the **done** lines,
- the **scope**: computers, project folders, repositories (`<owner>/<repo>`) and task or initiative
  ids. Folders are at least two levels deep and never contain `..`; a charter with no folder,
  repository or task is refused,
- the **classes** of step it covers (all ten of 6.1 unless the owner leaves some out),
- the **expected calls** the model lists up front, so one yes covers them,
- the **allowance policy** (below), a soft guide for helpers at once (default 20, at most 20), a
  no-progress rule (default 3 turns) and an **end time** (default 8 hours, at most 72).

Defaults come from `charters:` in the config (`default_hours`, `helpers_at_once`, `no_progress_turns`,
`allowance.owner_reserve_percent`, `allowance.pace_to`, `allowance.metered_soft_usd`).

A charter belongs to the **chat** (`web:<thread>`), set by the approval layer and never by the
model, exactly like a job card. A second `start` is a second approval and replaces the first.
`status`, `brief` and `end` only read or narrow. It ends on done, on its time, after the no-progress
turns, on **Stop**, and on **Stop everything** (which ends every charter before any helper stops).

## What it covers (6.1)

Inside the scope, with no card:

| Class | Covered when |
|-------|--------------|
| Work in a worktree | A file edit, a commit or a shell command inside a charter folder. A shell command runs with its sandbox confined to the charter folders (as a folder allow does); a host with no sandbox is not covered. |
| Publish | A push or pull request of an `hq/` branch of a charter repository, from the chat or from a helper the chat drives (`harness_session/charter_publish.rs`). Never a default or release branch. |
| Builds | A `host_run` of a workspace build or test kind, on a charter computer, in a charter folder. The `changes the computer` ask is lifted for these kinds only (`governed_tool.rs`, `host_changes_computer` against `always_ask_hard`); the hard asks (a tainted host, a command that reads a secret, a command outside its folder) stay, and any other command still asks. A build inside a work folder also runs with no card for the folder rule's own reason (`agent_host.host_run_unasked_in_work_folders`). Walk-away adds scripts, installs and feature-branch git (`WALK_AWAY.md`). |
| Grants | A helper's sandbox request to read or write a path inside a charter folder, from a helper the chat drives (`harness_session/charter_grants.rs`). A login, a refusal, a port or a host name is decided as before; a folder request from a connector or the handoff key is not a charter's. The grant says it came from the charter. |
| Driver limits | The chain's five-turn cap is lifted (`session_driver/chain.rs`), and a driven helper that reported done with nothing unsure and a task at review is closed by the driver itself, with no settle pings (`session_driver/charter.rs`). Turns in a row that change nothing end the charter. |
| Next freed task | The chain wake's prompt says the charter covers starting it (`session_driver/charter.rs`). |
| Follow-ups, CI and lane work | Follow-up: a task still in progress under the charter wakes the chat (`chain::assess`, "carry on, resume once"). CI and lane work: HQ fixes CI and rebases an already open pull request of the charter's repository on an `hq/` branch of the charter's host (`pipeline/scope.rs::chartered`); the default branch is the floor. The first lane move under a charter is explained once (`charter::lane_move_note`). |
| Tasks and watches | Task changes inside the charter's tasks, and a watch that ends before the charter does. |
| Helper messages | A message to a helper this chat started and drives. |

Once the chat has **read outside text**, work in a worktree and publish stop being covered, the
same rule a folder allow has. Builds, tasks, watches and messages to its own helpers stay covered,
as a command allow does, because their shapes bound them.

## The floor (6.2): always asks

A charter never covers these, a grant answered "for this charter" never covers them, and the store
refuses to keep such a grant (`hq_core::charter::floor_of_tool`, `hq_db::charters::add_grant`):

- **Merging, or pushing to a default branch.** HQ opens the pull request and the owner taps Merge.
  Nothing merges unattended, ever (`pr_merge` keeps its own read-then-merge card).
- Spending money, and sending as the owner (`google_workspace` and the like).
- Deleting outside a worktree, and bulk deletes in the vault.
- HQ itself: `config_edit`, `model_switch`, `host_update`, hosts, remote MCP, skills, my tools,
  routines, `job_card` and `charter` themselves.
- Credentials, secrets, the browser, `helper_setup`, unsandboxed helpers.
- The phone: `phone_adb`, and anything above the lowest rungs of phone control.
- Anything widened by tainted text: a charter made after outside text is asked, or refused when
  nobody is there to ask (`tainted_calls::job_card_refusal`, shared with job cards).

## Allowance policy (6.3)

There is **no dollar governor**. A subscription lane is a window of allowance, not a bill, and the
owner already sees it (`docs/LANE_QUOTAS.md`). What a charter adds is how lanes are paced:

- **Burst windows** (five hours) are free up to `quota.block_percent`. Using them fast is what
  they are for.
- **Budget windows** (week, month, credits) are paced to `quota.warn_percent` (or
  `block_percent` with `pace_to: block`) **minus the owner's reserve**, default 15 points. A lane
  projected past that line is pressed: it still takes work, after lanes that are not
  (`lane_gate::pressure_paced`, carried by `Work.pacing` into `choose::lanes_for_with`).
- A night run under a **job card with no charter** is paced the same way with the default reserve
  (15 points, burst windows free, paced to `warn`), so a night leaves the weekly and monthly
  lanes room for the owner's morning. Only the order changes: a pressed lane still takes work after
  lanes that are not, nothing waits, and a start with no lane is an error as before, not a charter
  wait (`charter_pacing::for_call`).
- A lane that cannot be read ranks after lanes with known room. Metered lanes (paid by the call:
  `harness_profiles.<n>.metered`, else a non-empty `*_API_KEY` in the profile `env`) come last
  (`harness_session/metered.rs`). The optional soft line (`metered_soft_usd`) is stored and shown;
  no cost reading takes a lane out of the order yet (techdebt).
- **Never stuck** (`hq_core::charter::allowance::plan`, the ladder): fall back to another lane,
  re-weight heavy work to a lighter lane, hand over a helper a vendor rate-limited, and otherwise
  queue with a timed wake. The wake is the earliest reset time HQ can read
  (`choose::next_opening`, a rest or a quota window), stored on the wait (`refill_waits`) and on the
  charter (`next_wake_at`, `wait_line`). The owner is told **once**; a question is asked only when
  every lane is blocked and the charter would end before one opens.

The ladder's pure rules and the routing pace are tested. The queue's timed wake runs for the
pipeline's refills and for a chat's own starts: a `harness_session_spawn` that finds no lane with
room, inside a charter, stores the wake on the charter (`charter_pacing::queued`), tells the model to
say it once and stop, and the pulse starts a turn when the wake falls due (below).

**The pulse carries a charter on.** With a charter that covers the driver's limits in force, the
owner away and nothing running, the pulse's wrap turn becomes a continue turn
(`hq_core::pulse::Action::Continue`, `hq-web/src/pulse.rs`): the same quiet rules (an unchanged state
never wakes the model twice), the charter's section in its prompt, and a cap that is the charter's
no-progress count, counted in continue turns that left the work as it was. A commit, task or helper
change starts the count over. A ended lane wait starts one turn even when nothing else changed.

## Where it is enforced

| Rule | Where |
|------|-------|
| The decision | `hq_core::charter::Charter::covers` over an `Act` built by `hq_tools::charter::classify`; floor first, then end, class, scope |
| The gate | `OwnerApproval::charter_cover` (`governance/charter_cover.rs`), called from `GovernedTool::owner_decision` only for a call that would ask and that no rule of its own forces to a card |
| Every decision is written down | `charter_audit` (append-only, 90 days): covered, outside and owner, with the class and the reason; `charter brief` reads it back |
| Only the owner makes one | `charter` is in `owner_attestation::attested_tools()`, zone C, `self_management`, and floor `HqSelf` |
| Helpers publish | `harness_session::charter_publish::allows_publish`, beside `job_card::allows_publish`, only for a helper whose `owner_thread` is the charter's chat and that is driven |
| Over, with a brief | Session supervisor `end_charters`: ends expired charters and raises one `charter-brief` item for each charter that ended |
| Stop everything | `hq-web/src/stop_everything.rs` (`charters` in the report) |

## Tests

Gate: `governance/charter_gate_tests.rs` (inside and outside the folder, another chat, ended and
expired, outside text, every floor tool with a charter and a grant). Model: `hq-core/src/charter/`
(tables for every 6.1 and 6.2 row, the ladder). Store: `hq-db/src/charters/tests.rs`. Tool and
classify: `hq-tools/src/charter/tests.rs`. Publish: `harness_session/publish.rs` tests. Pacing:
`lane_gate` and `choose` tests. Wake: `session_driver/pipeline/tests.rs`. Stop everything:
`stop_everything/tests.rs`. All unit tests: nothing has run against a real Mac, phone or vendor.

## Walk-away

Walk-away is one owner-wide charter with a synthetic scope, started from the app header and capped at 24 hours. It reaches every task and every project folder, may push non-protected branches, and also covers reversible self-settings. The floor is the same. See `WALK_AWAY.md`.
