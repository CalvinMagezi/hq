---
audience: build
order: 60
summary: "How skills improve from evidence, and the tests that gate each edit."
updated: 2026-11-19
---

# Improving skills from evidence

How HQ records what happened when a skill was used, turns that into outcomes you can trust,
and tests a change to a skill before it goes live. Nothing here rewrites a skill by itself.

Skills live in `.vault/skills/<name>/SKILL.md`. Changes to them go through the governed path
(`hq_tools::skill_edit`, the audit trail in `skills/_audit.jsonl`, `hq skills approve|reject`).

## What the model sees

Three things, and only the first is in the system prompt, so the cached prefix is the same from
one message to the next:

1. **The catalog**: one line per skill, its name and the first sentence of its description, cut
   near 110 characters. Hints are not printed. Put what the skill does and when to use it in that
   first sentence.
2. **The message's note**: the bodies of at most two `autoLoad` skills whose hints are in the
   message (longest hint first), and a line naming up to three other skills that fit it. The
   match is word overlap over names, descriptions and hints (`skills/rank.rs`), with no model
   call. A turn the owner did not type gets no such line.
3. **`load_skill`**: the whole body. A wrong name is answered with the nearest ones.
   `list_skills` gives names and short descriptions, or with `query` the skills that fit it.

Discord and Telegram still add auto-loaded bodies to the system prompt.

## What is recorded

Each time a skill is loaded (the `load_skill` tool, or the session auto-loading skills whose
hints match) one row is written to `skill_invocations`:

| Column | Holds |
|---|---|
| `skill_name`, `session_id`, `trigger`, `loaded_at` | which skill, in which session, how it loaded, when |
| `skill_hash` | SHA-256 of `SKILL.md` at load, the same digest `_audit.jsonl` keeps, so an outcome reads against the version that ran |
| `task_id` | the HQ task the session was working on, only when the runtime can say |
| `purpose` | `code`, `research`, `writing`, `review`, `planning`, `operations` or `general`, from the task's tags |
| `used` | `suggested`, `loaded`, or the review's verdict `helped`, `hurt`, `unused` |
| `outcome_score`, `outcome_status`, `outcome_source`, `outcome_ref` | how it turned out, from which kind of signal, and the id of the record that said so |

Only hashes, ids and values from fixed lists are stored; the database refuses anything else.
**No prompt, no document text and no task title or description is ever stored.** `outcome_ref`
points (`task:<id>`, `run:<id>`, `note:<version id>`), it does not copy. Rows from before the
columns existed keep NULLs, and NULL means "not recorded".

The task is never taken from anything the model wrote. A native session names it from the live
leases it holds; a call to `load_skill` names it from the identity the runtime attested.

## How outcomes are scored

A session exiting cleanly says the process finished, not that the work was good. So the score
comes from what happened to the work afterwards, and the exit is kept only as weak evidence.
The daemon task `skill-outcomes` (every 10 minutes, last 30 days) settles each load from:

| Signal | Outcome |
|---|---|
| the task went `ready_for_review`, then `complete`, completed by someone other than the people who worked it | `accepted` (score 1.0) |
| the task went `ready_for_review`, then back to `in_progress`, `to_do` or `blocked` | `reworked` (0.5) |
| the task went `ready_for_review`, then `complete`, but the completing actor is one that held a lease or moved it into progress or review, or was not recorded | no outcome |
| a sub-agent run review `accepted` / `partial` | `accepted` / `reworked`; `blocked` is ignored |
| someone other than the writer `accepted` / `superseded` / `disputed` a note written under the task | `accepted` / `reworked` / `rejected` (0.0) |

A signal counts for a load only if it came after the load, and the latest one wins. A task
still waiting in review has not been judged, and finishing a task without review is not
acceptance. A session that exits cleanly while its task is reopened therefore scores 0.5, not 1.0.

`outcome_source` says which kind of evidence set the score: `task_acceptance`, `run_review`
and `note_review` are observed outcomes; `review` (the post-session reviewer's opinion) and
`session_result` (how the session ended) are weaker and never overwrite an observed one.

## Regression fixtures

A skill may have `skills/<name>/fixtures.yaml` next to its `SKILL.md`:

```yaml
# Phrases that must make this skill's hints match (any one hint is enough).
triggers:
  - fix this spreadsheet
# Phrases that must not match any of its hints.
not_triggers:
  - write a poem about spring
# Steps the body must still contain. Compared ignoring case and runs of whitespace.
required_steps:
  - back up the original file
  - confirm before overwriting
```

All three keys are optional; an unknown key is an error, so a typo cannot silently disable a
test. At most 50 entries per list and 200 characters per entry. Hint matching is the real
rule the hint index uses (a whole word or phrase, case-insensitive), so a fixture cannot pass
here and fail in a session.

- `hq skills validate` runs them and reports a failure as `FAIL  <skill>: fixture: ...`. A
  skill without a fixtures file validates exactly as before.
- A change made by the post-session skill review (a patch, new hints, a new skill) must pass
  them before it is applied. One that fails is not applied: it is held in
  `skills/_proposed/` with what it broke on the audit line and in the notice, for
  `hq skills approve` or `hq skills reject`. An unreadable fixtures file blocks the change too.
- Approving a held change is your decision to override: update the fixtures if they are out
  of date, or `validate` will keep reporting the failure.

## What the review may change by itself

The post-session review reads the last part of the session, tool results included, so a page,
mail or note the session read reaches the model that writes the skill. That is why the change is
judged on its own text and not on how the session went: a tainted session's clean patch is as safe
as any other, and a bad one is bad either way. Nobody is asked about a change that passes all of
these:

- it adds a line to, patches, adds hints to, or creates a skill the review manages (one it wrote, or one you
  adopted with `hq skills adopt`); an unmanaged skill is never touched;
- the added text names no network command (`curl`, `wget`, `nc`, `scp`, `rsync` and the like) or
  outside URL, no credentials (keys, tokens, passwords) and no email address
  (`skills::security_flags`);
- it widens nothing (`skills::widening`): no added wording that skips approval, confirmation or a
  check ("without asking", "skip the confirmation", "auto-approve"); no removed line that states a
  safety, approval or privacy rule (a line rewritten stronger is fine); no new pointer to a tool that
  changes HQ's settings or starts other agents (`config_edit`, `skill_manage`, `harness_session`,
  `session_message_send`); no frontmatter change beyond wording and hints (required binaries, chained
  skills and the like); and no change over 2,000 characters added or removed, or one that removes
  half the skill;
- it passes the skill's fixtures, and `governance.skills_write_approval` is off. With it on, a
  `skill_manage` change is staged in `_proposed/` and raises the same Needs you request as a held
  review change (the new text is on the card; Approve puts it live, Decline drops it), so the
  phone and the web settle it, not only `hq skills approve`.

A change that passes goes live: the old text is archived (`hq skills revert <name>` restores it, and
asking HQ to revert the skill does the same), the audit line says what and why, and one quiet FYI
("Skills improved: ...") lands in Activity. It never pushes and never counts toward Needs you. A session
that read content from outside carries a `note:` flag on the audit line so the trail still shows it.
Each skill changes at most three times a day and the review makes at most three new skills a day.

A change that fails any check waits in `skills/_proposed/<name>/`, with the reasons on the audit
line, and raises one request in Needs you (source `skill_hold`, never silenced with the tips, never a
push). It says why it waits and shows what it adds. Approve puts it live (the request is tied to the
hash of the text it showed, so a newer proposal is never applied on an old yes), Decline drops the
proposal, and Dismiss leaves it staged. `hq skills approve|reject <name>` still works and takes the
request off the inbox. Text that tries to override instructions or carries an encoded payload is
refused outright and never staged.

**Keeping what it learns usable.** A smaller model has to follow these skills, so the review is
held to a shape:

- A lesson is normally one new bullet (`add`: a section and a line of at most 300 characters).
  It needs no quoting of the old text and changes no existing line. A line the skill already says is
  skipped, and a skill at 8,000 characters takes no more until a `patch` tidies it.
- A hint it writes is four words at most, and a skill takes no more than 8. Longer phrases rarely
  match a second request, and every hint is printed in the catalog on every turn.
- It does not create a skill whose name or description repeats one that exists.
- A change that waits for you is kept. Later changes are stacked on it, or carried into it when they
  go live, so there is one request per skill, holding everything. Approving a request the live skill
  has moved past is refused, so it cannot take a newer change back out.

**What it costs.** Each review is one model call. It is shown every skill as one line, with hints
only for the skills loaded recently, and the session without HQ's system prompt. After a short turn
it runs at most every 20 minutes. Set `backends.background` to run it on a cheaper model.

**Unused skills.** Once a day, a skill the review made that has not been loaded, changed or restored
for 60 days is set aside (`bundleOnly: true`, `retired: <date>`): no catalog line and no
auto-loading, but `load_skill` still finds it and `hq skills revert <name>` brings it back. Skills
you wrote or adopted, and the ones HQ ships, are never set aside. Nothing happens until the load
records themselves go back 60 days, or while `governance.skills_write_approval` is on.

**Changing several at once.** `skill_manage` with `action: batch` takes a list of up to 60 changes
(`create`, `write_file`, `remove_file`, `delete`, `revert`) and asks once. The card names every skill
removed and shows every new text whole, and the list is tried on a copy first, so one that would fail
is never put to you. A removed skill's other files move into its archive and come back with it.

**What was held before.** Earlier versions held every change from a session that read anything from
outside, and every new skill. `hq skills triage` (also run by the review in the background, at most
every ten minutes) reads each proposal the review staged, matched to its audit line by hash, and
judges it as above: clean ones go live (audit run id `triage`, old text archived), the rest become
requests. It leaves alone, and reports, a proposal the live skill has moved past, one the review did
not stage, and a new skill beyond the daily limit, which waits its turn. It never deletes a proposal.

## Solution notes

A skill is a procedure. A solution note is what was found out: a cause and its fix, a setup that
works, a conclusion and its reasons. They live in `Notebooks/Solutions/`, or in
`Notebooks/Projects/<Name>/Solutions/` when the work belongs to a project that has a folder
(`hq_tools::solution_notes`).

Two things write them. The post-session review, in the same model call as its skill changes, after
a session with enough tool calls (not when the turn already wrote its own note, and not while
`governance.skills_write_approval` is on). And a helper, which may give `solution` to
`report_done`. One note per problem: a second solve adds to the first. At most three new notes a
day, two additions to one note a day. Secrets are cut, text that tries to override instructions is
refused, and each note is recorded as an agent's writing, never as the owner's words. The review
posts one quiet FYI for each note it keeps.

They are found again by the questions they answer: in chat by the vault lookup, and by a helper
through up to three pointers in its first prompt (not for a helper started from outside text).
To drop one, delete the note.

## Evidence reports and proposals

`hq skills evidence [name] [--days N] [--json]` reads the invocation records (after settling the
latest outcomes) and prints, per skill and per version of it: loads, sessions, the outcome mix,
the verdicts, and the patterns that repeat. A pattern is one of:

| Pattern | Means |
|---|---|
| `reworked_outcomes` | work that used the skill keeps being reopened or rejected |
| `judged_harmful` | the post-session review keeps judging the skill harmful |
| `loaded_but_unused` | the skill loads and is then not applied |
| `reworked_for_purpose` | work of one kind (`code`, `research`, ...) that used it keeps coming back |
| `hints_did_not_activate` | an auto-loading skill keeps being loaded by hand |

A step missed again and again is not on the list: that would need the text of the work, which is
never stored.

**Thresholds.** A pattern counts as evidence only when it shows in at least 5 loads across at
least 3 sessions inside the window (30 days unless `--days` says otherwise). Smaller ones are
printed as "too small to count" with their sizes, and a skill with no pattern at that size is
reported as `insufficient evidence`. No proposal is made for it. Two versions of a skill are
compared with their load counts and flagged "small sample" when either has fewer than 5; a
difference is a correlation, not proof that the change caused it.

**Proposals.** `hq skills evidence --propose` writes `skills/_proposed/<name>/PROPOSAL.md` for each
skill with a finding: the pattern, counts, date range, skill version, example loads by invocation
id (with the task and the outcome reference where known, never quoted text), the likely kind of
change, and the regression fixtures that any change has to keep passing. It is evidence, not an
edit: it has no replacement text, `hq skills approve` refuses it, and `hq skills reject <name>`
dismisses it. The skill changes only through `hq skills edit` or the review, where the fixtures
gate the change.

## Retention and deletion

Raw invocation rows are kept 90 days. The daily `vault-cleanup` task then folds older rows into
monthly roll-ups per skill, version and month: counts, a score sum and outcome and verdict
tallies, with no invocation id, session, task or reference. `count_invocations` and
`mean_outcome` read the roll-ups too, so the numbers do not move when rows age out.

`hq skills evidence purge` deletes telemetry on request, for the owner at the command line only
(no tool, MCP route or web endpoint exposes the evidence or the purge):

```
hq skills evidence purge --id inv_1a2b3c4d          # one record
hq skills evidence purge --skill sheets             # one skill's records
hq skills evidence purge --from 2026-01-01 --before 2026-02-01
```

It prints what it would delete and changes nothing until `--yes` is added. A purge with no id,
skill or date is refused. Roll-up months that lie entirely inside a date range go with it.
Skills, their versions and `_audit.jsonl` are never touched.

## Programs a skill needs

`requires.bins` lists programs the skill shells out to. Without more, `hq skills validate` looks for them on the machine HQ runs on and calls a missing one an error, which is wrong for a skill about a tool on the owner's laptop when HQ runs on a phone. `requires.host: <name>` (a host as `host_list` shows it, or `default`) moves the check to that computer: validation and saving no longer look at HQ's own PATH, and `hq skills validate` and `hq doctor` ask that computer through `installed_programs`. A program it lacks, or a computer that does not answer, is a warning. `skill_model::validate::host_bin_issues` is the pure part; `all_skill_issues` in `hq-cli` wires it to the hosts.

Two more things follow from `requires.host`. A skill that names a computer is left out of a chat's catalog and auto-load while that computer is not connected (`SkillHintIndex::build_for_hosts`, fed from the host-build table in `builder/prompt.rs`; `default` stands for any connected computer), so a phone chat with no laptop pays nothing for laptop skills, and `load_skill` by name still works. And a helper cannot load skills (the vault's `skills` folder is read-only to it, `load_skill` is not among its tools), so `harness_session_spawn` takes `skills: [names]` (at most 3, 6,000 characters each, the owner's own chat only) and puts their text after the prompt (`skill_model::helper_brief`). Nothing about the helper's sandbox changes.

`learn-a-tool` is the shipped procedure for adding such a skill: find the program on a computer with `host_run`'s read-only looks (no card), draft a skill with `requires.host`, a `Verified:` line and a `Do not:` list, try it, save it with `skill_manage`. It is `bundleOnly`, so it has no catalog line; `host_run`'s description points at it.

## Skills HQ ships

Some skills come with HQ itself (`crates/hq-tools/assets/skills/`, listed in `BUILTIN_SKILLS` in
`crates/hq-tools/src/skills/builtin.rs`). Each one declares when it applies.

**Active.** A built-in is active when it applies and you have not turned it off. `hq` decides this
once per process, from the config it loaded.

These guarantees hold for active built-ins only. Where a built-in does not apply or is off, its
name is free, and any skill under it, yours or an agent's, is an ordinary skill. If the
built-in becomes active later, HQ's text takes the name back, and the earlier text is archived.

**Loading.** A session loading an active built-in always gets the text embedded in the binary,
never the vault copy. An edit to the copy, or a bundle, `SUMMARY.md` or `_proposed/` entry under
its name in any letter case, changes nothing a session sees.

**Changing.** Nothing changes an active built-in in place. `skill_manage`, the post-session
review, `hq skills create|edit|approve|delete|revert|adopt|unadopt` and proposal approval all
refuse its name.

**The vault copy.** Each `hq start` and `hq web`, which covers the phone too, and `hq skills sync`,
write every active built-in into the vault's skills folder for people to read, and bring a
differing copy back in step. The old copy goes to the skill's `archive/`, and the change is logged
in `_audit.jsonl` as `synced`. A copy is a mirror only: a process that never syncs still offers the
skill.

**Turning one off.** List it under `skills.builtin.off` in `config.yaml`:

```yaml
skills:
  builtin:
    off: [hq-task-brief]
```

The next sync removes HQ's copy (only files that are exactly a text HQ shipped) and keeps its
archive. The name is then released: a skill of
your own under that name loads and behaves like any other, and sync leaves it alone. The setting
is yours alone: `config_edit` refuses the `skills` key, and agents cannot write the config file.
A name in `off` that no built-in has is reported at start, because it is most likely a typo.

**Shipping a new skill.** Add its folder under `assets/skills/` and an entry in `BUILTIN_SKILLS`,
with an `applies` rule. A test fails if the two disagree. The text must pass `hq skills validate`
and the security scan, carry `provenance: {mintedBy: hq}`, and name nothing specific to one
installation. Text an agent writes into a mirror is still readable as a vault note (`vault_read`,
search). It is never loaded as a skill, but treat it like any other note an agent could have
written.
