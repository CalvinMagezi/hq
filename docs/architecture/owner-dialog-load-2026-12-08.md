# Owner dialog load: what reaches the owner and what changed (2026-12-08)

Follows section 3.2.5 and item 7 of `assistant-teamwork-scale-audit-2026-12-08.md`: over the last 500
helper sessions the command policy escalated 185 dialogs and allowed 3, and the owner answered 89.

## What I could and could not see

The per-kind counts of those 185 live in the Mac's event log, which this session could not read, so
this is not a measured breakdown. It is the policy's own rules read against the commands the repo's
own instructions tell a helper to run. Treat the ranking as a hypothesis until the new breakdown
(below) has run on the real log.

## Why so few were allowed

A policy allows a command only when a pattern names its leading words, and escalates anything it
does not name (`otherwise: escalate`). The built-in `builder` named a short list, so the commands a
helper runs most in this repo fell through:

| Kind of dialog | Example the old `builder` escalated | Now |
|---|---|---|
| Directory change | `cd <worktree> && cargo test` (the `cd` was unnamed, so the whole line escalated) | allowed |
| Test runner the repo mandates | `cargo nextest run -p hq-tools` | allowed |
| Other cargo that runs project code like `cargo test` does | `cargo doc`, `cargo run`, `cargo bench`, `cargo metadata`, `cargo tree` | allowed |
| Other JS runners | `bun run build`, `pnpm run lint`, `yarn run test`, `npm run check` | allowed (same script names `npm run` had) |
| Git that stays in the helper's own branch | `git merge`, `git cherry-pick`, `git pull`, `git rev-list`, `git describe`, `git merge-base` | allowed |
| Read-only GitHub looks | `gh pr view`, `gh pr checks`, `gh run view`, `gh issue list` | allowed (the host_run looks already allow these) |
| Output-only shell words | `sleep`, `date`, `basename`, `dirname`, `realpath`, `cut`, `tr`, `printf`, `true`, `false` | allowed |
| File commands inside the work tree | `mkdir -p out`, `touch x`, `cp a b`, `mv a b` | allowed only when every path is inside the session's folder |

The last row is new machinery: an `in_folder` list on a policy, judged with the session's folder and
directory in hand (`command_policy/in_folder.rs`), because a leading-word pattern cannot look at a
path. It is held to what an in-folder file edit already is: a path that leaves the folder or cannot
be placed (`$HOME`, `~`, a substitution), a flag that names a target or a link, a redirect, a `cd`
earlier in the line, `sudo` or a wrapper all send the line to the owner. `no_wider_than` compares
`in_folder`, so a lead cannot start a worker that may do more than it can.

## Left to the owner on purpose

These stay escalated; each needs the owner's yes to change:

- Installing code: `npm install`, `npm ci`, `bun install`, `cargo install`, `pip install`. Supply
  chain, and a pattern cannot tell `bun install` from `bun install left-pad`.
- `cargo clean` and `find` / `sed -i` / `awk` (they delete or rewrite, and a leading-word pattern
  cannot exclude their dangerous flags).
- `git checkout .`, `git rebase` (`-x` runs commands), `git stash`, anything that pushes.
- `gh pr create`, `gh pr merge`, `gh api`: they act on GitHub, not read it.
- Inline scripts (`sh -c`, `python3 -c`, heredocs) and anything that talks to another machine.
- File edits and path dialogs outside the session's folder (for example `/tmp`). A scratch folder
  could be allowed, but `/tmp` is shared with other processes; that is a widening to decide, not a
  safe kind.
- Dialogs that are not commands or edits (a question, a trust dialog) are never judged.

## Known limits of what I added

- The in-folder check is lexical, as the edit check already is: a symlink inside the tree that
  points out is not followed. The helper's sandbox is what contains that, not this rule.
- An existing session keeps the policy it started with. A worker started under an old stored
  `builder` that asks for `builder` today may be refused as wider than its starter until the starter
  ends. New sessions get the new list.
- Pre-existing and untouched: `echo`, `cat` and similar are allowed whatever a redirect after them
  writes to. The new in-folder rule refuses any line containing `>` or `<`, but the old allow list
  does not. Worth a separate look.

## How to measure the result

`harness_session_stats` now returns `policy.escalated_breakdown`: escalations by dialog kind
(`command`, `edit`, `path`) and by reason, most common first. A reason that names a command keeps
only the program and, for tools with subcommands (`git`, `cargo`, `gh`...), the subcommand: never a
path or an argument the agent wrote. Read it on the real log after the release, before and after:

1. Record `policy.escalated` and `dialogs.answered_by_owner` now (the baseline is 185 and 89 per 500
   sessions).
2. Install the release, run a day of normal helper work.
3. Read the same two numbers and the breakdown. The target is owner answers under 45 per 500
   sessions. Whatever stays at the top of the breakdown is the next candidate, with the same
   test: would an in-folder edit already allow it?

Unit tested only. No real helper was run against the new list.

## Retention (dry run)

`harness_session_stats` with `retention_days` (at least 7) counts ended sessions untouched for that
long, their events, all events older than the cutoff, how many of those sessions a task or a team
still points at, and the oldest event. Owner chat only. It deletes nothing, and there is no delete
path in this change. Removing rows needs the owner to read the numbers and say yes first; a deletion
rule should keep the sessions the report lists as still referenced.
