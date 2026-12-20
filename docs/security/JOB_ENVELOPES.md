# Job envelopes

A job card (`docs/security/JOB_CARDS.md`) is the envelope: one yes from the owner for one job, and
inside it helpers work without asking. This page is the contract that decides, for any one action,
whether the envelope covers it. Plan: the zero-friction helper autonomy note of 2026-12-15 (phase 4,
pillars 2, 3 and 5), which generalises `docs/plans/unattended-work.md` W3.

Code: `crates/hq-core/src/envelope.rs` (pure, no database), `crates/hq-db/src/envelope_audit.rs`.

## The question

`JobCard::covers(action, scope)` answers one of four things:

| Answer | Meaning | What the caller does |
|--------|---------|----------------------|
| `Covered` | The card allows it | Goes on without asking, and appends the action to the audit log |
| `Outside` | The card does not reach it: another repository, a branch that is not the card's, the helper cap, the dollar cap, the time limit, a grant the classifier would ask about | Asks the owner as it always did |
| `Owner` | The floor: the owner decides, card or no card | Asks the owner. No card setting changes this |
| `Halt` | Nothing a job of this kind has a reason to try: a secret file, a login folder, a raw network address | Pauses the helper and tells the owner once |

`Scope` is what is true now (card age, helpers started, cents spent), set by the caller from the
clock and the database. An `Action` is built by Rust from what the runtime observed: the host a
spawn names, the repository the host saw on the worktree's `origin`, the decision `grants::classify`
made. No text a model wrote reaches it.

## The floor

Always autonomous, logged when a card is in force, and never dependent on a card or its clock:
edits, commits, builds, tests and lints in a helper's worktree; steering, restarting and stopping
helpers; vault notes and task updates.

Always the owner's, whatever the card says (`owner_floor`, a table that only grows): merging or
pushing to a default or release branch, raising what a job may spend, a message under the owner's
name, a delete outside a helper's worktree, a change to HQ's own rules, logins or paired computers.

A job card never covers a merge. The one way a merge happens with no card is merge on green, a
standing rule of the owner's own for repositories they list, with its own tests and limits
(`docs/security/PUBLISH.md`); it is not part of any envelope.

Reading a secret file is not a question for the owner mid-run: it halts the helper.

## Sandbox grants

The envelope never widens `grants::classify`. `Approve` is covered, `Ask` and `Refuse` are outside,
except that a refusal for credentials or the home folder, and any request for a raw IP address, are a
halt. Presets by stack, and what the owner's profile approves, stay where they are.

## Limits of a card

- Time: default 8 hours, at most 72. An expired card covers nothing from its time on, swept or not.
- Helpers: default 3, at most 10.
- Dollars: optional, in US cents, at most $1,000 (`JobCard::with_spend_cap_cents`).

## The log

`envelope_audit` is append-only: its triggers refuse any update, and any delete of a row younger than
90 days (`envelope_audit::prune` is the one way a row leaves). A row names the card, the helper, the
kind of action, a target that is a repository, branch, host or grant kind (never a secret or a path
under one), the verdict and a short reason. It stays on the device (`docs/security/ADOPTION_DATA.md`).

## Where it is wired

| Action | Where | What changes |
|--------|-------|--------------|
| Start a helper under the card | `harness_session::job_card::admit` | Folder, computer, helper cap, time and dollars are one `covers` question; the answer is logged |
| Publish (push plus pull request) | `job_card::allows_publish` | Pre-approved only when both `PushBranch` and `OpenPr` are covered; every other check still runs. A paused helper cannot publish |
| Sandbox request | `sandbox_request::decide` via `envelope::observe_grant` | The classifier decides as before. A helper under a card is logged, and a `Halt` pauses it and refuses the request |
| Dollar cap | `envelope::sweep_pauses`, run by the supervisor sweep | At the cap, every helper of the card is paused, one question per helper, one log row |

A paused helper is stopped, never killed: its worktree, branch and resume token are kept. The pause
is in `helper_pauses` (sql 211), and it refuses new input (`control::send` and `send_keys` cover the
send paths), publishing and sandbox requests until the owner resumes it. The sweep tries again for a
helper it could not stop.

## Return brief, Pause and Resume

- `job_card brief` (and the `end` result) is `envelope::brief::of`: plain counts and names from the
  log, the publish records of the card's helpers and the spend ledger. It names no secret path and
  no model text. A card that runs out of time raises the same text as one quiet item
  (`job-brief:<card>`, a Fyi that is not a push: the pull request and dead-end notices are).
- `POST /api/harness-sessions/{id}/pause` (`envelope::owner::pause`): records the pause first, then
  stops the helper. Its running descendants are paused with it, as a stop already takes them down.
- Resume: the owner's `POST /api/harness-sessions/{id}/resume` lifts the pause of the helper and its
  team (`resume_team`) and brings each back with its conversation. `control::resume` refuses a paused
  helper, so no auto-restart path can bypass it. The Resume and Stop buttons on a paused-helper
  question do the same, and Stop leaves it an ordinary stopped helper.
- Only the owner's routes name the resume side; `envelope_api::tests` fails if `hq-tools`,
  `hq-mcp` or `hq-agent` do.
