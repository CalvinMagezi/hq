# Walk-away mode

One decision, "go, for 3 hours", instead of a yes at every step. While it is on nothing asks you
anything: HQ carries on inside the work you already gave it, sets aside the few things it does not do
without you, and gives you those as one list when it ends. It ends by itself. It is a charter
(`docs/security/CHARTERS.md`) that belongs to you, not to one chat, with a short list of things that
wait for you. Design brief: vault note `HQ-Walk-Away-Hosts-Tiny-Models-Kibiina-2026-12-20`, section H.0.

## Turning it on and off

- Phone: the clock in the chat header opens "Walk away for how long?":
  1 h, 3 h or until 7 AM. Nothing is open-ended: 5 minutes to 24 hours. An optional line says what the
  work is. While it is on the header says how long is left and a strip under it has **+1 h** and
  **Stop**. The web shows a walk-away the phone started, and starts none itself: it has Skip permissions
  (`docs/security/SKIP_PERMISSIONS.md`), and turning that on ends walk-away.
- Server: `GET/POST /api/walk-away`, `POST /api/walk-away/extend` (one more hour, never past a day from
  now) and `POST /api/walk-away/stop`. All behind the owner's web token.
- **Stop everything** ends it with every other charter. When the time is up it ends by itself, whether
  or not anything was running, and a quiet spell never ends it early.
- Only that route makes it. The `charter` tool makes a chat's own charter under the chat's scope and
  cannot name this one; `crates/hq-tools/tests/walk_away_stays_with_the_owner.rs` fails if any other
  code creates a charter under `hq_core::walk_away::SCOPE`.

## What it covers

Everything an ordinary charter covers, over your whole work instead of a list, and a little more:

| What | Covered |
|------|---------|
| Builds, tests, checks, installs from a project's lockfile, codegen, a project's own script, its containers | In any project folder you work in (the usual places and `agent_host.host_run_work_roots`), on any computer. `host_run/walk_away.rs` and `host_run/walk_away/tools.rs` hold the shapes. |
| A shell line (`sh -c "cd app && pnpm test 2>&1 \| tail -40"`) | When every step in it is a look or ordinary project work by itself. A variable, a glob, a redirect to a file, a push or a delete inside one is not read, and the line is set aside (`host_run/walk_away/shell.rs`) |
| Git on a feature branch | Commit, rebase, merge, revert, cherry-pick, checkout, worktrees, and `git push [--force-with-lease] origin <branch>` of a repository you allowed HQ to publish to (`github_write.repos`, `agent_host.publish.repos`), with its pull request (`gh pr create`, nobody named on it) |
| A push of a feature branch to any other repository | Only when the outbound check read everything it would send on that computer and found nothing (`host_run::outbound`), and never forced. A `agent_host.publish.repos` list you set still wins |
| Tasks, watches, helper messages, follow-ups, CI and lane work | Any task, not a list |
| HQ's own reversible settings | The model, skills, slash commands, routines and job cards |
| Delete, move, copy, `git reset --hard`, `git clean` inside a project | Only with a restore point (below). Without one the call does not run and the step waits for you |
| Helpers | Up to 20 at once, still sandboxed. Walk-away never turns a sandbox off |

Which branch is checked out, and where `origin` goes, is read on the computer the command names
(`host_run/repo_facts.rs`), never on the hub's own disk. When that computer cannot say, a command that
depends on it is set aside.

What the chat has read does not end walk-away's cover (the owner's word, 2026-12-21: nothing asks while
it is on). A chat's own charter keeps the older rule, where outside text ends its cover for files, shell,
pushes and settings. The floor below, and each rule that forces a card by itself, are unchanged.

Rules that force a card by themselves do not read the charter, so in a chat that read outside text
these are set aside while walk-away is on. They are the injection defence, and listed here so none is kept
silently (`tainted_calls.rs`, `injection_eval.rs`, `owner_attestation.rs`):

- a call to a remote MCP server, typing into a running coding agent, a phone change, a calendar or
  device change, opening in your browser an address HQ wrote that is long or may hold something private
- a web fetch or search that carries text the model composed after outside text, or a read of a
  project secret
- a settings change (model, config, a job card, a charter, a topic move) after outside text
- the outbound check on a push: a secret in the diff, a destination nobody expected, a diff it
  cannot read

## The floor: what is always set aside

Checked first, so nothing above can cover it (`charter::Floor`, unchanged):

- spending money or raising a limit
- messages, mails or posts to other people in your name
- production deploys, store or package publishes, releases (`publish`, `deploy`, `release`, `login` and
  `token` anywhere in a command)
- merges, and any push or git write on a default or release branch, forced or not
- HQ changing its own security: keys, logins, sandbox, approval rules, new tools or builds, the
  `charter` tool, hosts, MCP servers, updates
- permanent deletes outside a project folder, and bulk vault deletes
- anything text from outside asked for beyond the work you gave, and all of phone control

## Restore points and Undo

Before a covered delete, move, copy, `git reset --hard` or `git clean`, the computer keeps a picture of
the repository (every file git does not ignore) and another after the command. `host_undo` puts back
what that one command changed, and only where nobody has changed it since (`docs/AGENT_HOST.md`,
"Restore points: the way back from a command"). The end summary lists the steps that can be put back.

What a picture cannot hold stays with the card: a file git ignores (`target/`, `node_modules/`, `.env`),
a nested repository, the repository itself, anything over the size limits, and any folder that is not a
git repository. Those ask as before, and a covered call that cannot get a restore point does not run. A
build or script a walk-away covers also gets a point when it can, so an install that rewrote a lockfile
can be undone; there it never decides whether the command runs. Undo itself always asks on a card in
chat, since it writes over what is on the disk now.

## What happens to what is set aside

You do not see it until the end. The call does not wait inside the turn: it is parked at once, the model
is told to carry on with everything else (`parked::set_aside_text`), and the card is in no list, no chat
and no count while walk-away is on (`notifications_api::set_aside_while_away`). `GET /api/walk-away` says
how many there are, and **Stop** shows them at once. Neither the phone nor web push buzzes for them, then or
afterwards (`quiet_hold::mark`). A `notify_owner` message, a reminder, a CI watch and a sign-in still
ring, and something that broke (a full disk, a computer out of reach) is still in the list.

A question HQ would have put to you (`ask_owner`) is HQ's to settle when every part has an option it
recommends and nothing in it is risky (R0 or R1, worked out by HQ): it goes with its own pick and says so
in its reply. Any other question is set aside like a call.

When it ends there is one message, and it is what rings: how long, what HQ did without asking, and what
waits in Needs you. Each card lasts a full day from that moment, and answering one starts the chat it came
from again.

HQ's own turns (a pulse, a driver, a follow-up) act under it too: a build in a covered folder runs on
them with no card (`GovernedTool::unattended_charter_cover`).

## Limits kept from the charter

- `helpers_at_once` is enforced when HQ starts a helper (`charter_pacing::helpers_full`): past it the
  start waits for one to finish.
- `metered_soft_usd`, when a charter sets it, takes paid lanes out of the routing once they have spent
  that much since the charter began.

## Not built yet

See `docs/techdebt/walk-away-*.md`: approving what already waits when walk-away starts, a restore point
and Undo, and the parts of phone control that could be covered.
