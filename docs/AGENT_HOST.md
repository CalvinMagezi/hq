---
audience: build
order: 20
summary: "The built-in host that runs coding agents in sandboxed panes."
updated: 2026-11-19
---

# Agent host

`hq host` is HQ's built-in host for long-lived agents: coding agents, and the
general-purpose agents (Hermes, OpenClaw) that HQ uses for monitoring,
research and review but never for code (see "General-purpose agents" in
[AGENT_SESSIONS.md](AGENT_SESSIONS.md)). It runs each agent
in a pseudo-terminal, keeps an emulated screen and scrollback you can read back,
and accepts typed input. It is where every agent session HQ starts runs,
on this machine or on a machine you paired (see [JOIN_A_MACHINE.md](JOIN_A_MACHINE.md); on Windows the host runs inside WSL2, see [WINDOWS.md](WINDOWS.md); HQ Lite on native Windows has no host).

## macOS: a stable signature

macOS ties its folder-access approvals (Documents, Desktop, Downloads) to a program's code
signature, and an ad-hoc signature changes with every build, so every update would ask again,
and an agent started with no one at the screen hangs waiting. `hq host install` therefore
makes a certificate for this machine (`HQ Local Code Signing`, in
`~/.hq/hq-signing.keychain-db`, an empty-password keychain holding nothing else) and signs
`hq` with it. Approve the prompt macOS shows the first time; it stays approved.

After that, `hq update` signs each new build with the same certificate before it replaces the
old one, and so do a source rebuild through `scripts/install-hq.sh` and a self-update. They do
this only on a machine that has already run `hq host install`, so an update never creates a
keychain for someone who did not ask for one. `hq host sign <path>` does the same for a binary
you put in place yourself. If signing fails, the update and the host still go ahead with a
warning, and macOS asks again. `hq doctor` shows whether the running `hq` has the stable
signature.

The update that first brings this in is applied by the older `hq`, which does not sign, so it
lands ad hoc. Run `hq host sign "$(command -v hq)"` once afterwards (it only replaces the file,
nothing running is touched); macOS asks once more at the next host restart, because this is a
new identity to it. Later updates sign by themselves.

The certificate's key sits in that keychain and `codesign` uses it without a prompt. A program
running as you can therefore sign its own binary with it, and macOS would treat that binary as
HQ for folder approvals. HQ's host-run agents cannot reach it (the host sandbox hides `~/.hq`),
and the keychain files are masked from agent file tools and from the chat shell's sandbox (unless
`governance.bash.sandbox` is `off`). A
program that may run `codesign` can still ask macOS to use the key without reading the file, so
treat it like the other keys in your home folder. A Developer ID signature held in CI would
close this and replace the local certificate; the project has no Apple developer account yet.

## Run it

```
hq host serve            # run the host in this terminal (Ctrl-C stops it)
hq host status           # protocol and host version, pid, number of agents, lockdown
hq host stop             # ask a running host to exit
hq host reload           # move the running host to the build now on disk, terminals kept
hq host lockdown "why"   # emergency stop: stop every agent, start none (see Lockdown)
hq host unlock           # lift a lockdown; only works on this machine
hq host sign <path>     # macOS: give an hq binary the stable local signature (see above)
```

All of them take `--dir <path>` (default `~/.hq/run/host`). The directory is
created with mode 0700 and holds:

- `host.sock`: the control socket, mode 0600.
- `operator.token`: a random secret, mode 0600, created on first start. A token
  file that is not a regular file owned by you with mode 0600 is refused, and so
  is a `--dir` that is a symlink or belongs to someone else.
- `host.lock`: held while a host runs. A second `serve` on the same directory
  fails; a socket left behind by a host that died is replaced.

## Protocol

One JSON object per line over the socket, at most 1 MiB per line. Requests are
`{"id", "method", "params"}`, replies are `{"id", "result"}` or
`{"id", "error": {"code", "message"}}`.

The first request on a connection must be `hello` with
`{"protocol_version": 1, "token": "<operator token>"}`. Anything else before it
gets `unauthenticated`. A wrong token gets `unauthorized`, a different protocol
version gets `protocol_mismatch`.

| Method | Params | Result |
|---|---|---|
| `host.status` | none | `protocol_version`, `host_version`, `pid`, `agents`, `agents_working`, `agents_blocked`, `binary_stale`, `lockdown` (`reason`, `source`, `at`, or null) |
| `host.lockdown` | optional `reason` | `{"lockdown"}`; stops every agent and refuses every start until `hq host unlock` (see Lockdown). There is no unlock method. |
| `host.workspace` | none | `root` (the HQ folder, `~/Documents/HQ`, created if missing), `os`, `wsl`, `explorer_path` (the `\\wsl$\...` path on WSL2, else null) |
| `desktop.look` | none | what the desktop app on this computer shows in its own terminals, read from its presence notes (`~/.hq/desktop/presence`): `app` (`running`, `stale` when no note is recent, `not_running` when there are none), `updated_secs_ago`, `agents_working`, `agents_waiting_for_you`, and per space its `name`, `folder`, `stale` and `panes` (`pane`, `folder`, `agent`, `state`, `for`, `for_secs`). Terminal titles are never included: a program sets its own title, so it is outside text. Read-only; allowed through the gate |
| `desktop.term` | `{method, params}` | one call against the desktop app's own terminals' host (`~/.hq/desktop/terminals`, a different host from this one, so the owner's shells keep running without the helper sandbox and HQ's helpers keep it). Looks: `agent.list`, `agent.get`, `agent.read`, `agent.read_since`, `agent.pending`, `agent.wait`, `agent.head`, `agent.files`. Types: `agent.send_text`, `agent.paste`, `agent.prompt`, `agent.send_keys`, `agent.answer`. Anything else (start, stop, resume, remove, run) is `desk_refused` here; opening one is `desktop.term_open`, below. A lockdown on this host refuses the typing calls (`locked_down`). A typing call that reached the pane stamps `~/.hq/desktop/driven/<pane>.json` (a time only), which `desktop.look` reports as `hq_input_secs_ago` on that pane for an hour. Allowed through the gate; HQ's tools reach it as the host name `<host>:desk` |
| `desktop.term_open` | `name`, `cwd?`, `check?` | a new login shell of the owner's own, with no sandbox, in the desktop app's terminals host. `name` starts with `ag-`; at most 8 such panes. Leaves a note in `~/.hq/desktop/opened/` that the app turns into a tab. Refused under lockdown; fenced. With `check` it only says whether one could be opened, so no card is filed for one that cannot. Used only by `desk_terminal` after the owner's card (`docs/security/DESK_TERMINALS.md`) |
| `desktop.mod_list`, `desktop.mod_put`, `desktop.mod_set`, `desktop.mod_undo`, `desktop.mod_remove` | `{}`, `{text, on?}`, `{id, on}`, `{id, digest}`, `{id}` | desktop mods (`docs/DESKTOP_MODS.md`) in `~/.hq/desktop/mods/`. `mod_put` checks the mod file text with the same checker the window uses and refuses a mod that is not whole with its problems (`bad_mod`), keeps the file it replaces for Undo, and with `on: true` records the owner's yes for exactly those bytes (the chat card they tapped); it returns the file's `digest`, its `standing` and what it does in sentences. `mod_undo` takes back that one put and only while the file still has the `digest`. A mod is data, never a script: it can only change colors and add buttons that type a listed command into one of the owner's terminals when the owner presses them. Allowed through the gate |
| `host.dirs` | optional `path` (the HQ folder when absent) | `path`, `parent`, `dirs` (`name`, `path`), `truncated`; only folders inside the HQ folder, symlinks out of it refused |
| `host.mkdir` | `name`, optional `parent` | `{"path"}`; one folder name (no slashes, colons, `~`, `$` or backticks), idempotent |
| `host.stop` | none | `{}` |
| `host.reload` | none | `{reloading, kept, restarted}`: the host becomes the build now on disk; `kept` terminals keep running, `restarted` agents are stopped and resumed (see Reloading) |
| `worktree.add` | `repo` (a folder in the repository), `session` (names the worktree's folder), and `branch` (with an optional `from` ref the new branch starts at; send no `from` key when there is none) or `detached` (a commit or ref) | `path`, `repo` (the repository's main folder), `branch`, `head`, `created`, and `copied` and `not_copied` (the gitignored paths a `.worktreeinclude`, or the host's `default.worktreeinclude` in its HQ folder, brought in, and those it could not) when not empty; a git worktree at `<HQ folder>/worktrees/<repository>/<session>`. A branch that does not exist is made at `from`, else at the repository folder's current commit; one checked out in another worktree is refused with `branch_in_use`. Names that could be read as options are refused. Called again for the same session and branch, it returns the existing worktree. |
| `worktree.status` | `path` (a worktree under `<HQ folder>/worktrees/`), and optionally `against` (a commit or ref) | `{branch, head, changed, ahead, behind}`: the count of paths with uncommitted changes, and the commits ahead of and behind `against`; both null without `against` or when it names no commit. HQ passes the commit the session started at. Allowed over the gate. |
| `worktree.integrate` | `path` (a team's integration worktree under `<HQ folder>/worktrees/`, on a branch `hq/...`), `from` (the member's branch, `hq/...`) | `{result: "merged", commit, files, commits}`, `{result: "already"}` or `{result: "conflict", files}`. Adds the member's work to the integration branch as one commit with one parent (never a merge commit, so the branch can be published), computed with `git merge-tree` and taken in with a fast-forward. The member's author is kept. Refused (`refused`) for an integration worktree with uncommitted changes, a branch that is not `hq/*`, or a branch folded into itself. A conflict moves nothing. Merge drivers the repository names never run: each is turned into one that fails. Allowed over the gate; an older host refuses it. |
| `worktree.remove` | `path` | `{removed, dirty, ignored}`; only a worktree under `<HQ folder>/worktrees/`, and only when `git status` is clean, otherwise it is kept (`dirty: true`). Also kept when its helper wrote files git ignores that no build makes again: `ignored` names up to ten. Not checked for a detached checkout. The branch keeps every commit. |
| `agent.spawn` | `name`, `argv`, `cwd`, optional `agent` (kind, for state detection), `resume_argv` (see Restarts), `env` (object), `rows`, `cols`, `scrollback_rows` | agent info |
| `agent.list` | none | `{"agents": [...]}` |
| `agent.get` | `name` | agent info |
| `agent.head` | `name` | `{"head": {sha, subject, branch} or null}`: the commit the agent's folder is at |
| `agent.files` | `name`, `paths` (at most 12) | `{"files": [{path, state, bytes, sha256}]}`: for each path, `found` (a regular file inside the agent's folder, with size and SHA-256 up to 16 MB), `missing`, `not_a_file` or `outside` (leaves the folder by `..`, an absolute path elsewhere or a link; never opened). HQ asks for the files a task's acceptance names, for the finish record. Allowed through the gate; an older host refuses it and HQ says it could not look |
| `agent.read` | `name`, optional `source` (`visible`, `recent`, `recent_unwrapped`, `styled`; default `recent_unwrapped`; `styled` is `recent` with color and style as ANSI escape sequences), optional `lines` (last N, 0 or absent for all) | `{"text", "truncated"}`; text is cut to its last 400 KiB, at a line start, when longer |
| `agent.send_text` | `name`, `text` | `{}` (raw bytes, as given) |
| `agent.paste` | `name`, `text` | `{}` (bracketed paste when the program enabled it) |
| `agent.prompt` | `name`, `text` | `{}` (paste, short pause, Enter) |
| `agent.send_keys` | `name`, `keys` (`enter`, `esc`, `tab`, arrows, `pageup`, `ctrl+c`, ...) | `{}` |
| `agent.resize` | `name`, `rows`, `cols` | `{}` |
| `agent.attach` | `name`, optional `rows` and `cols` (the viewer's window; the pane is resized to it first), optional `scrollback` (most older rows to send, default 5,000, at most 20,000) | `{rows, cols, attach: 1}`, then the connection becomes a stream of frames (see "Attaching a window"). Operator socket only; not for ACP agents |
| `agent.set_detect` | `name`, `agent` (a kind with a state rule file, or `null` to stop) | `{}`; reads the pane's screen with that kind's rules from now on, for a shell someone started an agent in. A pane spawned with `agent` keeps its own kind. The Terminals window sets it when it finds an agent in a pane's process tree |
| `agent.wait` | `name`, `until` (`exit`, `quiet` or `state`), optional `timeout_ms`; for `quiet` `quiet_ms`; for `state` `states` (list, required) and `stable_ms` (default 300) | `exit_code`, or agent info |
| `events.poll` | optional `after` (a `last_seq`), `timeout_ms` (default 25000, at most 60000) | `{events, last_seq, lost}`: waits for events after `after`; without `after` it returns the current `last_seq` at once. An event is `{seq, name, kind (spawned, state, exited, removed), state, rule}`. `lost` means events were dropped, so re-read `agent.list`. Numbers start from the clock, so they keep rising across host restarts. |
| `agent.report` | `event` (a hook event name), optional `session_id`, `notification_type`; `name` for the operator (a pane token implies its own) | `{}` |
| `agent.set_resume` | `name`, `argv` | `{}`; replaces the command a restart runs (the agent must have been spawned with `resume_argv`) |
| `agent.awaiting` | none | `{"agents": [{name, agent, cwd, env_keys}]}`: restored agents waiting for their environment |
| `agent.resume` | `name`, `env` (object, must cover every name in `env_keys`) | agent info; `missing_env` leaves it waiting |
| `agent.kill` | `name` | `{}` |
| `agent.remove` | `name` | `{}` |

Unknown fields in params are an `invalid_params` error. Rows and columns must be
1 to 1000, `scrollback_rows` is capped at 100000, and `cwd` must be an existing
absolute directory (otherwise `spawn_failed`; the host never falls back to the
home directory).

At most 64 connections are served at once (one more gets `too_many_connections`),
a connection that sends no `hello` within 5 seconds is closed, and a reply that
cannot be written within 10 seconds drops the connection. `host.stop` answers
first and then stops the host.

`agent.kill` and `agent.remove` stop the process and everything it started: the
process group gets SIGHUP, then SIGKILL after 2 seconds if the leader is still
running. `agent.wait` with `until: exit` returns only after the output the
process printed last has been read, so a read right after it sees the tail.

Agent names match `[a-z][a-z0-9_-]{0,31}` and are unique. Agent info has `name`,
`argv`, `agent`, `resumable`, `title`, `state`, `rule`, `pending`, `pending_seq`, `cwd`, `pid`, `status` (`running` or `exited`), `exit_code`, `rows`,
`cols`, `bytes_seen`, `quiet_ms`, `age_ms`. Error codes include `agent_not_found`,
`name_taken`, `invalid_name`, `invalid_keys`, `spawn_failed`, `agent_exited`,
`agent_blocked`, `no_dialog`, `stale_dialog`, `invalid_option`, `typed_option`,
`no_cursor`, `answer_unverified`, `timeout`, `invalid_params`, `unknown_method`,
`bad_request`.


## Attaching a window

`agent.attach` is for a window that draws one terminal pane live (the desktop app's Terminals).
It answers like any request, then the connection stops being JSON lines and carries binary frames
in both directions until either side leaves. The process keeps running when the viewer goes.

Frame: `[kind u8][length u32 little-endian][payload]`, payload at most 1 MiB.

| kind | name | direction | payload |
|---|---|---|---|
| 1 | `SCROLLBACK` | host to viewer | older rows to write above the screen, each logical line ended with `\r\n`. Always sent first, empty on the alternate screen |
| 2 | `SCREEN` | host to viewer | rows u16, cols u16, then escape sequences that redraw the screen from a blank terminal of that size, including colors, cursor and input modes (alternate screen, mouse, bracketed paste) |
| 3 | `OUT` | host to viewer | output bytes, exactly as the process wrote them |
| 4 | `EXIT` | host to viewer | exit code, u32 |
| 5 | `CLOSE` | host to viewer | short reason; the stream ends |
| 16 | `INPUT` | viewer to host | bytes to type into the pane |
| 17 | `RESIZE` | viewer to host | cols u16, rows u16 |

The paint and the stream are taken under the emulator's lock, so no output falls between them.
A viewer that falls more than about 8 MiB behind is dropped (`CLOSE`, "too slow or detached"), so
it can never slow the pane; it attaches again and gets a fresh paint. Unknown frame kinds are
ignored, so a newer viewer can talk to an older host. The last resize wins when two viewers are
attached. Typing is raw bytes: nothing here answers a dialog or checks what is typed, which is why
the call is on the operator socket only.

## Agent state

When a pane is spawned with an `agent` kind that has a rule file (`claude`,
`claude-code`, `codex`, `copilot` and `github-copilot` today), the host works out its state from the screen and
the terminal title: `idle`, `working`, `blocked` or `unknown`. Agent info carries
`state` and `rule` (the rule that decided; absent when nothing matched, which
means idle). A kind with no rule file has no `state`. `agent.wait` with
`until: "state"` returns once the state is one of `states` and has held for
`stable_ms`, so a one-frame flicker is not taken for a change.

Rule files are TOML (the format and its provenance are in `docs/provenance/herdr.md`): each rule names a screen
region and a gate of phrases or patterns, and the matching rule with the highest
priority decides. They are built into the binary (`crates/hq-host/src/detect/manifests/`);
there is no fetching from anywhere at run time. Screens captured from real
Claude Code, Codex, Copilot CLI, Antigravity CLI and pi sessions, each labelled with the state the agent was really
in, are in `crates/hq-host/tests/fixtures/` and are checked on every test run.

### Dialogs as data

A blocked rule can also say how to read the dialog it recognised, so a caller
gets the question and its options instead of a screen to interpret. A rule file
names dialog shapes in a `[dialogs.<name>]` table and a blocked rule points at one
with `dialog = "<name>"` (or writes it inline as `[rules.dialog]`). This needs
engine version 4. The table gives:

| Key | Meaning |
|-----|---------|
| `kind` | `command`, `edit`, `path`, `question`, `trust` or `other`; `kind_when` refines it when a line matches |
| `top`, `footer` | The dialog's first line, found by searching up from the footer, and its key hints (the footer must be within the last few lines) |
| `question` | The question line; options are read only below it, so numbered lines inside a command are never options |
| `command_block` or `command_line` | The command, file or path: the lines between two markers, or a line's first capture |
| `option` | An option line, with a `label` capture and a `num` capture when options are numbered |
| `selected`, `remember`, `typed` | The option the cursor is on; options that widen what the agent may do from now on ("don't ask again", "remember this path"); options that open a text field |
| `answer`, `decline` | `arrows` (default) or `digit`, and the keys that dismiss the dialog (`esc` by default) |

The dialog is read from the screen, and from up to 2000 lines of scrollback when
it is taller than the screen, so a long heredoc arrives whole up to 32 KiB; past
that it is cut and marked `truncated`. A cut text keeps its beginning and its end (where
the question and the options are) and says how much of the middle it left out. `command_cut`
says whether the command or path itself may be incomplete (capped, or the dialog's top was
out of reach): a long file body under a whole command leaves it false, and a command policy
judges such a dialog by the command. Box borders are stripped.

Agent info carries a short `pending` (kind, question, command, options; long
fields shortened) and `pending_seq`, the number an answer must name. A new
dialog gets a new number and a `state` event with `pending_seq` set, even when
the agent was already blocked; a dialog read a moment after its block was
announced takes that event's number, so one block is one alert. The cursor
moving within a dialog does not change it.

- `agent.pending {name}` returns `{state, rule, pending_seq, pending}` with the
  whole dialog, its `text` and its `decline_keys`.
- `agent.answer {name, seq, option | decline: true}` answers it. A `seq` that is
  not the current dialog's is `stale_dialog`, so an answer never lands on a
  dialog the caller did not read. With `arrows` the host moves the cursor, waits
  until the screen shows it on the chosen option, and only then presses Enter
  (`answer_unverified` when it never gets there; Enter on whatever is highlighted
  can be a "remember" option). It then waits up to 3 seconds for the dialog to
  go and replies `{registered, agent}`; `registered: false` means it is still
  there. A `typed` option is refused (`typed_option`): decline and send the
  message as a prompt instead.

The host does not judge who may pick which option. HQ does: only the owner may
pick a `remember` option (see `harness_session_answer` in
`docs/AGENT_SESSIONS.md`).

### Reading from a cursor

`agent.read_since {name, cursor?, lines?}` returns the lines that scrolled off
the screen since `cursor`, the screen as it is now, and `next`, the cursor for
the following call (no cursor starts one at the end). Only scrollback is final:
an agent redraws its screen in place, so the screen comes whole every time, and
one that draws a full-screen view (Copilot) scrolls nothing off. The cursor is
opaque; when the rows it marks are gone it is placed again by content, and when
that fails the reply says `reset` and holds the newest lines. At most `lines`
(default 200, at most 5000) come back, newest kept, with `skipped` counting the rest.

### Done, the change counter and events

Agent info also carries `done` (a turn finished and the agent has not worked
since) and `state_seq`, a number that goes up each time the
state changes. HQ alerts once per `state_seq` value, which is how a finished
turn or a blocked dialog is reported once and not once a minute. The host sends
an `events.poll` event for every change, whether an agent reported it or its
screen showed it, and HQ's daemon long-polls it so the supervisor runs within
seconds of a change; its once-a-minute sweep stays as the safety net.

### Agent-reported state

Claude Code can tell the host what it is doing. HQ launches it with
`--settings <run dir>/hooks/<name>.json`, a per-launch file (mode 0600), so
nothing is written to your own Claude configuration. The file runs
`hq host report` on `SessionStart`, `UserPromptSubmit`, `Stop` and
`Notification`; the command prints nothing and always succeeds, so a missing
host never disturbs the agent. The host then knows the agent's state as the agent
reports it, and the agent's own conversation id (`agent_session_id`, the id
`claude --resume` takes). Agent info shows `rule: "hook:<event>"` when a report
decided the state.

The screen still has the last word where it is more reliable: a dialog on screen
is `blocked`, a reported `blocked` ends when the dialog is gone (approving one
fires no hook), and a reported `working` that has printed nothing for 15 seconds
while the screen reads idle gives way to idle (an interrupted turn fires no
`Stop`).

Each pane gets its own token (`HQ_HOST_TOKEN`) and the socket directory
(`HQ_HOST_DIR`). That token can call `agent.report` for its own agent and
nothing else: any other method, or another agent's name, is `forbidden`. It
lives in memory only and stops working when the agent is removed. Anything the
agent runs can read it, so it can also misreport its own state, which the
agent could do by printing to its screen anyway.

### What the host does not protect against

Without a sandbox an agent runs as the same operating-system user as the host.
It can read `operator.token` in the host directory (`HQ_HOST_DIR` is in its
environment) and do everything the operator can, and it can read the MCP config
files under `mcp/`, which hold the HQ tokens of the other sessions. The pane
token and the scope check only keep an honest agent in its lane.

### The process sandbox

`agent.spawn` takes a `sandbox`; HQ sends one for every launch on a built-in
host (`agent_host.sandbox`, default mode `process`). In process mode the host wraps
the agent in `sandbox-exec` (macOS) or `bwrap` (Linux) and refuses to start it
when that is not possible. How much it takes away depends on the profile,
`agent_host.sandbox.profile`:

- `open` (the default): the agent works as you would in a terminal. What is walled off is
  HQ itself, other accounts' logins and, by default, your credential stores.
- `strict`: a narrow allowlist for reads, writes and the network, for agents nobody is
  watching and machines that hold more than you want them to see.

```yaml
agent_host:
  sandbox:
    profile: open          # or strict
    hide_credentials: true # open only; false lets agents use ~/.ssh, gh, aws, ...
```

The host's own gate (`hq host serve` refuses unsandboxed agents) looks at the mode, so an
`open` agent counts as sandboxed. A host that predates profiles ignores the setting and
applies the strict policy; HQ sends the strict allowlist along in either case so such a host
still reaches the model. `hq host status` shows each agent as `process/open`, `process/strict`
or `none`.

#### Client folders: `strict_paths`

Folders whose code is confidential run under `strict` even when the default profile is `open`:

```yaml
agent_host:
  sandbox:
    strict_paths: ["~/clients/*"]   # a path or a glob; `*` matches inside one folder name
    allow_domains: ["registry.npmjs.org", "github.com", "crates.io", "static.crates.io"]
```

A session whose working directory (or worktree) lies under a listed path gets the strict
profile: the network is the allowlist, credential stores are hidden and writes stay in the
project. The allowlist is `api.anthropic.com`, the Claude account's own `https` gateway when its settings name one in `ANTHROPIC_BASE_URL`, the HQ MCP endpoint and `allow_domains`; add the
package registries, the git host and the model APIs your project needs, then read the denied
hosts the proxy logs. If the strict sandbox cannot be applied the launch fails; it never falls
back to `open`. The list is empty by default. `hq doctor` prints the strict paths and the
allowlist in force.

#### The open profile

An open agent can read and write anything your user can, use the machine's network directly
(no proxy and no allowlist, so a package registry, a git remote, a database or a dev server on
localhost, and a Docker socket all work), share `/tmp`, `/var/tmp` and `/run`, and use the
machine's devices. `git push -u`, a repository's own hook installer, `brew install`,
`cargo install` and `npm install` behave as they do in your terminal.

What it cannot do:

- **Read or write HQ's own files.** The host directory except its own `agent.sock`, hook and
  MCP files (the operator token and every other session's token live there); `~/.hq`; the
  vault's `_data` folder (the database with sign-in tokens, owner approvals and paired
  devices, and the TLS and web push keys); and the config file in force (`HQ_CONFIG_PATH`,
  `~/.hq/config.yaml` or `/opt/hq/config.yaml`) with its backups and every `*.env` file beside
  it. A server installed with `deploy/install.sh` keeps its env files in `/etc/hq`, root-only,
  out of every agent's reach. The env files older service units loaded from beside the config
  (`mcp.env`, `openrouter.env`, `gws.env`, `gh.env`) are still masked even when you have none, so
  an agent cannot create one for such a unit to load at its next start; under bubblewrap the
  host makes each missing one, empty and private, so the mask has a file to land on. The host
  resolves the vault and config the way HQ does on its own machine when `hq host serve`
  starts, so restart the host after moving either. `hq host install` writes `HQ_VAULT_PATH`
  and `HQ_CONFIG_PATH` into the service when they are set in the shell you run it from, and
  the host logs an error at start when the vault it would protect does not exist.
  Hiding the host directory stops reads of `host.sock`, and on macOS, where a unix-socket
  connect counts as outbound network rather than a file read, a connect to it is denied as
  well, so a pane cannot sit on the host's pending connection slots; the agent's own
  `agent.sock` stays reachable for its hooks.
- **Change what HQ loads into its own sessions or acts on.** The vault's `_system`,
  `_threads`, `Agents`, `_agents`, `skills` (and its older spellings `Skills` and `_skills`),
  `_commands`, `_mailboxes`, `_moc`, `_plans` and `_embeddings` folders are read-only to it,
  and the folders above them cannot be renamed. A file in `_mailboxes/relay` is acted on as a
  request, so a pane cannot leave one there. Notes elsewhere in the vault stay writable.
- **See other processes' environments** (`ps eww`, `/proc/<pid>/environ`), which hold the
  daemon's and the other agents' tokens. The price is that `ps`, `lsof` and `kill` show only
  the agent's own processes: a server an earlier session left running is invisible, so pick
  another port.
- **Read other accounts.** Other Claude profiles (`~/.claude-<name>`); the default `~/.claude`
  and `~/.claude.json` when a launch profile sets its own `CLAUDE_CONFIG_DIR`; and the login
  and history directories of the other coding agents (`~/.codex`, `~/.gemini`, `~/.cursor`,
  `~/.hermes` and so on). Each agent keeps its own and none can read another's.
- **Read or write your saved logins** (by default): `~/.ssh`, `~/.gnupg`, `~/.aws`, `~/.azure`,
  `~/.kube`, `~/.docker`, `~/.config/gh`, `~/.config/gcloud`, `~/.config/gws` (and `gws-<name>`),
  the Vercel folder (`com.vercel.cli`), and the files `~/.netrc`, `~/.npmrc`, `~/.git-credentials`,
  `~/.pypirc`, `~/.cargo/credentials` (and `.toml`) and `~/.terraform.d/credentials.tfrc.json`.
  This default is kept on purpose: anything an agent can read it can send anywhere,
  and a prompt-injected agent would use your keys as readily as you would. The cost is that
  `git` over ssh, `gh`, `aws`, `az` and `kubectl` do not work from an agent until you allow them.
  An agent that needs a cloud or package login asks for that one with `sandbox_request`, and you
  answer on a card (`docs/AGENT_SESSIONS.md`, "Cloud logins"). `hide_credentials: false` lifts the
  default for every agent. `agent_readable` reveals one directory or file, read-only, to one kind of
  agent without that. `~/.azure` is given as a private copy, since `az` writes to its folder.
- **Read your browsers' data**: the profile folders of Chrome, Chromium, Brave, Edge, Firefox,
  Safari, Arc, Vivaldi and Opera, which hold your cookies and saved passwords, whatever
  `hide_credentials` says. A browser an agent starts for a test needs a profile of its own (Playwright
  makes one). For a page you are signed in to, it asks for your browser through HQ.
- **Write the files your own tools run later, outside the sandbox**: shell startup files
  (`~/.zshrc`, `~/.bashrc`, `~/.profile` and the others), `~/.gitconfig` and `~/.config/git`,
  login items (`~/.config/autostart`, `~/.config/systemd/user`, `~/Library/LaunchAgents`),
  `~/.claude.json`, and Claude's `settings*.json` and `hooks` in its config directory. Also
  what HQ itself runs or serves: the `hq` binary (`~/.local/bin/hq`, `~/bin/hq`, the binary
  the host runs from and the path it was started as, and `self_update.install_paths`), the
  MCP client configs `hq mcp install` writes (`~/.cursor/mcp.json`, VS Code's user `mcp.json`
  and `settings.json`, Claude Desktop's config, `~/.copilot/mcp-config.json` and `mcp.json`, opencode's and
  Antigravity's) and Codex's `~/.codex/config.toml`, each of which names commands its client
  runs later; and the web UI HQ serves (`web_static_dir`, or each folder HQ would look in up
  to the one it serves from), unless it lies in the agent's own project. HQ no longer looks
  for its UI in a `web` folder beside the binary (except on Windows) or, with the vault at
  `~/.vault`, in `~/web/dist` or `~/apps/hq-web/dist/client`, all of which any program you
  run could create ahead of the installed UI. The directories
  above them cannot be renamed, so `~/.local/bin` cannot be moved aside for a planted copy;
  other files in them stay writable. Codex and Copilot cannot record a folder as trusted in
  their own config from inside the sandbox, so the host does it before the launch (see the
  agent table). What your start files `source`, what your git configuration includes, and the
  usual shell folders (`~/.oh-my-zsh`, `~/.config/zsh`, `~/.config/fish` and a few more) are
  read-only too, unless they are the agent's own project. So are the programs HQ runs by itself
  (`git`, `gh`, `gws`, `az`, `kubectl`, `vercel`, `hq`, `rg` and the document tools such as
  `pandoc`, `tesseract`, `pdftotext` and `soffice`), wherever the host's PATH finds them, with the
  Homebrew or npm package each one leads into. The price: an agent cannot `brew upgrade` one of
  those; do it in your own terminal. A project's own `.git/hooks`, `.git/config`,
  `.mcp.json` and `.claude/settings.json` are writable.
- **Read the HQ desktop app's own data** (its web view's storage and cookies), where the app's
  sign-in to HQ is kept.
- **Start `open`, `osascript` or `launchctl`** (macOS), or look up the launcher service. An app
  started that way runs outside the sandbox.
- **Drive the machine's control sockets.** The open profile shares `/run`, so the Docker
  daemon socket and the user's systemd-manager and session-bus sockets under
  `XDG_RUNTIME_DIR` (`systemd/private`, `bus`, `docker.sock`) are masked: a connect to one
  fails, so `systemd-run --user` and `docker` cannot reach a manager that would start a
  process outside every namespace. The agent's own SSH, gpg and keyring sockets in the same
  directory stay reachable. On macOS the equivalent is blocked by the denied launcher service.

This leaves one residual on Linux under this profile: the network namespace is the machine's
own, so a service listening on an abstract unix socket (one with no filesystem path) is still
reachable, and an X11 server at `/tmp/.X11-unix` is reachable if one is running. Neither carries
HQ's own authority; both come with sharing the machine's network, which the open profile does on
purpose. Use `profile: strict` (it gets a private empty `/run` and its own network namespace) for
agents running on untrusted content on a machine where that matters.

One more thing shares the machine's network: HQ's own web server. An open-profile agent keeps
loopback, so if HQ's web runs on this machine with no `web_auth_token` set, the agent can call
`http://127.0.0.1:<web port>/api/...` with `curl` and act as the owner through the web API (a
command-line request sends no `Origin`, so the origin guard does not stop it). This is the
tokenless-loopback convenience working as designed, not a hole the sandbox can close while the
network is shared: the API is the owner's, reached from the owner's machine. When you run agents
on untrusted content, set `web_auth_token` (every web and API call then needs the bearer token,
which is not in the agent's environment) or run those agents under `profile: strict` (its proxy
network reaches only the model and the listed hosts, never loopback). The strict profile's
`loopback_ports` opens a named local port to an agent deliberately; the web port is not one of
them unless you add it.

This is a wall around HQ, not a boundary against an agent that means harm. It reaches
everything else you can, and a prompt-injected agent can read a file and send it anywhere.
The guard against that is the agent's own permission mode and classifier, as in your terminal.
Under bubblewrap a rule needs a path that exists, so before each launch the host makes every
protected directory you do not have yet, private to you (mode 0700): `~/.config/systemd/user`,
`~/.config/autostart`, `~/.config/git`, Claude's `hooks`, the vault folders above and a web UI
folder HQ would look in. It does not make files, since an empty one would change what your
tools do, so a protected file you do not have can still be created by an agent there: a
`~/.zshrc` or other shell startup file, `~/.gitconfig`, Claude's `settings.json`, an MCP client
config you have never written, or `hq` in a bin directory it is not installed in. Nor does it
make `skills` in a vault that keeps its skills under an older spelling (`Skills`, `_skills`):
HQ would switch to the new empty folder. The host warns about that case instead; rename the
folder to `skills`. Seatbelt denies a path whether it exists or not. The directories above a protected
path (`~/.config`, `~/.claude` and the like) cannot be renamed or removed, so a protected path
cannot be moved aside and replaced; work inside them is unaffected. `allow_domains`, `writable`,
`readable` and `loopback_ports` do nothing under this profile.

#### The strict profile

The agent:

- cannot read the run directory except `host.sock` and its own hook and MCP
  files, nor `~/.ssh`, `~/.gnupg`, `~/.aws`, `~/.kube` or `~/.hq`, nor the vault's `_data`
  folder or HQ's config file and the env files beside it, wherever they are, and cannot
  write the vault folders HQ loads into its sessions (as under the open profile);
- can write only its project, `~/.claude`, caches and the temporary directories
  (plus `agent_host.sandbox.writable`);
- cannot see other processes' environments;
- can read under your home directory only what the policy lists (its own state,
  tool installs, shell and git configuration, caches, and `agent_host.sandbox.readable`),
  plus the files your own `~/.gitconfig` and `~/.config/git/config` include (for example a
  `~/.gitconfig-work` named by an `includeIf`), read-only, one level of nesting, never inside a
  login folder, `~/.hq` or outside home, so git works in the repositories the condition matches,
  and cannot write `~/.claude.json`: the host records trust for the project
  itself, so the agent cannot plant an MCP server command there;
- can connect only to its own egress proxy, the agent socket (`agent.sock`,
  pane tokens only, with its own connection limits, so an agent cannot crowd the
  operator off `host.sock`) and any `agent_host.sandbox.loopback_ports` (below). The proxy allows
  `api.anthropic.com`, a Claude account's own `https` gateway (`ANTHROPIC_BASE_URL` in the
  account's `settings.json`, which the sandbox keeps read-only, else the launch profile's), the HQ
  MCP endpoint and `agent_host.sandbox.allow_domains`,
  resolves names itself, and refuses private, loopback and link-local addresses
  unless the endpoint is the MCP one or a listed loopback port. A tunnel must open with a TLS hello naming
  the host it asked for. Every decision is logged
  (`agent.egress`); a denied host shows up there so you can add it.

Two opt-in settings widen the strict profile for one machine's own needs:

```yaml
agent_host:
  sandbox:
    # A local model server and the adb server on the agent's machine.
    loopback_ports: [11434, 5037]
    # Only Claude Code may read gh's configuration, and never write it.
    agent_readable:
      claude: ["/home/alice/.config/gh"]
```

`loopback_ports` lets an agent reach those ports on its own machine. A client
that sends loopback requests to the proxy (curl does) gets there through it as
plain HTTP, logged like any other request, on every platform. On macOS the sandbox also allows a
direct connection of any protocol to exactly those ports, which is what adb and
clients that ignore `HTTPS_PROXY` (Dart's `HttpClient`) need. Under bubblewrap
loopback inside the sandbox is the sandbox's own, so only the proxied HTTP path
works there. Every agent on the host gets these ports: a port that drives
something (adb reaches every attached phone and emulator) is a capability, so
list only what agents should have.

`agent_readable` maps an agent kind (`claude`, `codex`, `agy`, `hermes`, ...;
not a harness or profile name such as `claude-code`) to paths only it may read.
Naming one of the credential directories exactly (such as `~/.config/gh`) lifts
its hiding for that agent alone and keeps it read-only. `~/.hq` is never
revealed.
Paths use the agent machine's absolute paths; one that does not exist there is
skipped.

The host itself decides whether the sandbox is optional. `hq host serve` refuses
to start any agent that is not under the process sandbox (either profile), whoever asks over the
socket or through the gate; start it with `--allow-unsandboxed` to lift that, and
`agent_host.sandbox.mode: none` in HQ only matters then.

Agents nobody is watching are stopped: a session silent and not working for
`agent_host.idle_reap_hours` (default 24, 0 turns it off) is stopped by the host, even
if HQ is down, and is not restored at the next start. HQ marks it exited and
tells you, and the conversation can be resumed. `hq host status` lists every
agent with its state, sandbox mode, idle time and age. A busy agent is never
reaped.

Under the strict profile each agent also gets what it needs to be that agent: its own login and history directory
(`~/.gemini` for Antigravity, `~/.codex`, `~/.cursor`, `~/.copilot`, `~/.pi`, `~/.hermes`,
`~/.openclaw` and so on, and never another agent's) and the HTTPS hosts it
signs in and reaches its models through. Those defaults are verified for Claude Code and
Antigravity; for agents that talk to whichever provider you configure (opencode, kimi, qwen,
and the general-purpose agents hermes and openclaw) add the provider's host to
`agent_host.sandbox.allow_domains`. Only Claude Code is handed an HQ session token and MCP
configuration; a general-purpose agent is never wired into HQ that way.

#### Your own MCP servers and instructions stay out of a strict helper

The network allowlist is not enough on its own. A coding agent loads every MCP server in your own
configuration, and a local one runs inside the sandbox and reads whatever the sandbox lets it,
while a remote one on an allowed host (HQ's own gateway is one) answers with your key. Your
personal instruction files can also say things a helper must not act on (merge your own pull
requests). So under the strict profile a helper gets HQ's one session server and nothing else
(`crates/hq-host/src/isolation.rs`):

| Harness | What the host does | Checked |
|---------|--------------------|---------|
| Claude Code | `--strict-mcp-config --no-chrome`, `ENABLE_CLAUDEAI_MCP_SERVERS=false`, your `CLAUDE.md` masked | on the real binary: `cargo test -p hq-host --test isolation_real_claude -- --ignored` |
| Codex | `-c mcp_servers={}` ahead of HQ's own `-c`, your `AGENTS.md` masked | unit tests only; not run against a real Codex |
| Copilot CLI | your `~/.copilot/mcp-config.json` and instructions masked | unit tests only |
| Cursor | your `~/.cursor/mcp.json` masked | unit tests only |
| the rest (Antigravity, opencode, pi, kimi, qwen, hermes, openclaw) | nothing: they have no per-run switch and their settings file also holds the login | n/a |

A masked file reads as empty (bubblewrap) or is refused (Seatbelt). Files that also hold a login
or trust record (`~/.claude.json`, `~/.codex/config.toml`, `~/.gemini/settings.json`) are never
masked. The flags are kept with the agent (`mcp/<name>.isolate` in the host directory), so a
restart applies them again. A launch the chat started after it read outside text is refused for a
harness in the last row, with the harnesses that can be isolated named; HQ also refuses to start a
strict helper on a host that predates the `isolate` request, and says to update it. A strict
helper that has no HQ connection at all is told so in its brief and in the launch report
(`hq_tools_connected: false`), instead of being told to call tools it does not have. The one list
of tools a helper's token can call is pinned by a test in `crates/hq-mcp/src/gateway.rs`.

The sandbox policy is kept in `session.json` and applied again on restore.
`agent.list` shows each agent's mode and profile and `host.status` counts agents running
with `none`.

A strict agent cannot write `~/.claude/settings*.json`, `~/.claude/hooks`, or in its
project `.git/hooks`, `.git/config`, `.mcp.json` and `.claude/settings*.json`,
where it could plant code you run later outside the sandbox, nor move the project's `.git` or
`.claude` folder. The same holds in a repository it was given beside its project. A folder it was
given counts by its real path: one that has become a link by the next start is not opened. A
linked worktree opens its repository's git folder only when that repository names the worktree
back. And it cannot start
`open`, `osascript` or `launchctl`. The host refuses to start a strict agent in a
directory that contains your home, the host directory or a secret directory.

What the strict profile does not stop: the agent still reads and writes your project and
`~/.claude` (outside the read-only files above); on macOS the Keychain stays reachable because Claude Code keeps its
login there; a kernel flaw or an allowed domain is out of scope. On Linux
(including WSL2) `bwrap` has no network of its own, so the agent reaches the proxy
through a unix socket and a relay inside the sandbox; a path that does not exist
(a `.mcp.json` the project lacks) cannot be protected there, and each agent gets a
private empty `/tmp`, `/var/tmp` and `/run`.

The host bounds what a client can make it hold: 128 agents, 64 KiB of command
line each, window titles cut to 256 bytes, conversation ids limited to short
plain tokens, `agent.wait` to 10 minutes, a reply that would not fit one
protocol line replaced by an error, and a pane that stops reading its terminal
fails a write after 5 seconds instead of holding the connection. A client also
refuses a host directory that is not owned by you and private to you.

#### Git the host runs

The host itself runs git, outside every sandbox, in repositories an open agent can write:
`worktree.add`, `worktree.status`, `worktree.remove`, the `.worktreeinclude` copies, and
`agent.head`. A repository's configuration can name commands git runs on its own, and those
would run with the host's reach rather than the agent's. So host git runs with
`core.fsmonitor=false`, no hooks (`core.hooksPath=/dev/null`, which also stops
`post-checkout` on `worktree add`), no transport at all (`protocol.allow=never`, so no lazy
fetch, `core.sshCommand` or remote helper), `log.showSignature=false` (no `gpg.program`), and
every filter driver the configuration names emptied for that command, the ones named by the
submodules checked out in it included. The only diff the host
asks for is `git diff-tree --no-ext-diff --no-textconv` between two trees, so `textconv` and
external diff drivers never run.

Those settings are read before the command runs, so on top of them git runs inside the open
profile's wall (`git_wall.rs`): it sees the repository and everything a terminal sees, but not HQ's
own files, nor your logins unless the command is a push or signs a commit. The same goes for the
copy that sets a worktree up, for the desktop app's look at what changed, and for the git other
parts of HQ run in a helper's folder. It costs about 4 ms a command. Two cases have no wall: a
repository that is the vault or lies in it, and a machine with no sandbox program.

A publish pushes to the one address it checked, and refuses a remote that lists more than one.

#### What a turn changed

For an agent driven over ACP, the host looks at the agent's folder before its first turn and
after each turn ends (`crates/hq-host/src/turn_changes.rs`). A picture is a tree object of every
file git does not ignore, made with `git add -A` and `git write-tree` against a private copy of
the index, so the repository's own index, branch and files are never touched. The difference
between two pictures is what the turn changed: files with a status and line counts, how far HEAD
moved, the files the agent said it edited that git shows no change for (`claimed_unchanged`), and
the files that changed without an edit report (`unreported`). It rides on the pane's `acp.changes`
and reaches the task comment (`mission::turn_note`), the finish record (`docs/AGENT_SESSIONS.md`) and the session status (`turn.changed`, with
`outside_owns` when the session owns paths in a shared folder). Counts and paths only; no file
content leaves the host. The only write into the repository is the objects for new or changed
files, which git prunes on its own. A folder that is not a repository, a repository git cannot
read in 20 seconds, and a terminal agent have no record, and HQ falls back to the agent's own list.

The one operation that does use the network is `worktree.publish`, which pushes a branch the
host has checked and opens its pull request. Its own checks and limits are in
`docs/security/PUBLISH.md`.

The `git` it runs, like the `bwrap` it wraps agents in, is taken from a directory only root
can write (`/usr/bin`, `/bin`, `/usr/local/bin`, then any such `PATH` entry), never from the
first match on `PATH`: a service's `PATH` can include `~/.local/bin`, which an open agent can
write. Only when no root-owned copy exists does it use the first on `PATH`, with a warning.
The services `hq host install` writes also list `~/.local/bin` and `~/bin` after the system
directories.

HQ's own git tools (`git_status`, `git_log`, `git_diff`, `git_commit`, `git_pr`) run git the
same way, since they too run outside any sandbox in repositories an agent may have written.
Two differences: a diff is always taken with `--no-ext-diff --no-textconv`, and a push
(`git_pr`) needs a transport, so it keeps every other pin and refuses outright when the
repository's own configuration names a program a push would run (`core.sshCommand`,
`core.gitProxy`, `core.askPass`, a credential helper, a remote's receive-pack). A signing
program set in the repository's configuration falls back to the standard one; one the owner set
globally is used as it is. `git_commit` therefore no longer runs the repository's hooks.

What is left: filter drivers are read from the configuration just before each command, so an
agent that adds a new driver in the moment between the two can still have it run once by the
host. The strict profile closes that, since a strict agent cannot write `.git/config`. Running
host git inside the agent's own sandbox would close it for the open profile too; that is not
built yet.

### Agent compatibility

What each agent needed to start under the strict sandbox, and whether it has been run signed in end to
end. Under the open profile none of the state directories or hosts below need listing; the agent
only needs its login. A launch that fails for a reason on this list is a known quirk, not a new bug. Login state is
the user's: HQ cannot sign an agent in for you, and an agent with no login shows its own sign-in
screen.

| Agent | Run signed in | What HQ does for it |
| --- | --- | --- |
| Claude Code | yes | Writes only its config directory; `DISABLE_AUTOUPDATER=1`; project trust recorded by the host. Hooks named in its settings must live in a readable path (add the directory to `agent_host.sandbox.readable`, and any state directory to `writable`), or the prompt hook fails and every prompt is blocked. |
| Antigravity (`agy`) | yes | Own state in `~/.gemini`; Google sign-in and model hosts allowed; trust dialog answered at launch. |
| Codex | yes | Starts with `--no-daemon` (its daemon check reads other processes, which the sandbox forbids), also on resume. In a worktree HQ made for a helper, the host adds `[projects."<path>"] trust_level = "trusted"` to `~/.codex/config.toml` before the launch, so the "Trust this folder?" dialog does not stop a background run. |
| Cursor | yes | No `--trust` (headless only); the workspace trust dialog appears on first use in a folder and the first prompt can be lost to it, so send the prompt again. `*.cursor.sh` allowed. |
| pi | yes, reaches its model | Session directory is `{home}/.pi/hq-sessions/<id>` on the host that runs it. Uses whichever provider you logged into, so add that provider's host to `agent_host.sandbox.allow_domains` (Google's Gemini API is built in). |
| GitHub Copilot, opencode, kimi, qwen | no | Hosts for the first are built in from its documented domains; in a helper's worktree the host adds the folder to `trustedFolders` in `~/.copilot/config.json`; the others depend on the model provider you configure, so add it to `agent_host.sandbox.allow_domains`. |

Every Node-based agent (Cursor, pi) needs `NODE_USE_ENV_PROXY=1` to send its requests through the
egress proxy; the host sets it for all agents.

## Lockdown

The kill switch for agents nobody asked for. While `lockdown.json` (mode 0600)
sits in the host directory, `agent.spawn` and `agent.resume` answer
`locked_down`, and a host that starts up restores nothing. A lockdown forgets
the agents it stopped and any waiting ones, so unlocking brings none of them
back by itself; the agents' own transcripts stay, and HQ keeps what it needs to
resume one on purpose (`harness_session_resume`).

- **Locking** is open to everyone who can drive the host: `hq host lockdown
  "<reason>"` on the machine, the `host.lockdown` method (also through the ssh
  gate), HQ's `host_lockdown` tool, which locks every host when none is named
  (from a claude.ai connector it waits for the owner's approval like the other
  host tools, since one call stops every agent everywhere), and the **Stop all** button on the web app's Workbench page (beside New agent,
  one tap and a confirmation on a phone; `POST /api/workbench/lockdown`). The
  Workbench names any locked computer above its agent list.
  It kills every agent the host runs with its whole process group at once (no
  grace period, so a child that ignores SIGHUP dies with its running agent;
  children left behind by an agent that already exited are not reached). A start that raced
  the lockdown is killed as soon as it lands. `hq host lockdown` writes the
  file before it asks the host, so new starts are refused even when the host is
  wedged or down. A host that cannot write the file stays locked in memory
  until it restarts.
- **Unlocking** is only `hq host unlock` on that machine, which deletes the file.
  No method unlocks, so a key that can drive the host from elsewhere cannot lift
  a lockdown, and sandboxed agents cannot reach the directory.
- **The breaker.** `hq host serve` locks itself when more than `--max-starts`
  agents (default 50) start within 10 minutes. It refuses the start that went
  over but stops nothing already running. Only starts that succeeded count;
  agents restored or resumed after a restart do not.
- **The cap.** `--max-agents` (default 64) bounds the agents running or waiting
  at once, so a slow leak stops at a known number. A host running a large fleet (more than 64 agents,
  or a burst of more than 50 starts in 10 minutes) passes higher values to
  `hq host serve`, for example `--max-agents 256 --max-starts 300`, and raises the
  matching `agent_host` ceilings (`spawn_limits`, `teams`, `max_driven_sessions`), which go up to
  500 live sessions and 6000 starts an hour. Saved agents over the cap at
  startup wait instead of being dropped.
- **Alerts.** A lockdown is an event (`kind: lockdown`, the reason in `rule`).
  HQ's daemon raises an action-needed inbox item and an interrupting relay
  message for it.
- **Tests.** A cargo test binary that resolves a real host through
  `NativeBackend` refuses every call it makes to the machine's own host
  directory or to a remote over the real `ssh`; a test uses a temporary host
  directory or a stand-in program. A test that forgot its folder once started
  real agents this way.

The lockdown covers agents this host runs. Agents a person starts in a terminal,
and other tools that start agents, are outside it.

## Restarts

The host keeps `session.json` in its directory (mode 0600). It lists every
running agent that was spawned with a `resume_argv`: the command that continues
the old session, for example `["claude", "--continue"]`, together with its
working directory, agent kind, size and the names (never the values) of the
extra `env` variables it was started with, so no key or token is ever written
to disk. The file is rewritten when an agent is spawned, removed, told to stop, or
exits.

On `hq host serve` the host starts each listed agent again with its
`resume_argv`, in the same name and directory. These are fresh processes: what
survives is whatever the agent itself resumes (Claude Code's conversation, for
instance), not the old process or its scrollback. An agent that exited, was
removed or was told to stop is not listed. One that cannot be started (its
directory is gone, say) is reported and skipped; the others still come back.
Agents spawned without a `resume_argv` are not brought back.

An agent that was started with extra `env` is not started on its own, because
the host no longer has those values. It is listed by `agent.awaiting` and starts
when whoever launched it calls `agent.resume` with the values again (HQ rebuilds
them from the same profile and session id it used at launch). An agent started
without extra `env` still comes back by itself.

A host that stops cleanly (`hq host stop`, SIGTERM, Ctrl-C) stops its agents but
leaves them listed, so the next start brings them back. A host that is killed or
crashes leaves the file as it was, with the same result.

`session.json` holds commands the host will run, so it is used only when it is a
regular file owned by you with mode 0600 inside a directory you own; otherwise it
is ignored and reported. A file that does not parse is moved to
`session.json.unreadable`.

### A computer with no service manager

A host updates itself however it was started: by launchd or systemd, by a script, or by you in a
terminal. It becomes the new build in place (see below), so nothing has to start it again.

What a service manager adds is a way back from a new build that dies. Without one, the host asks
the new build whether it can take over before putting it in place, and leaves a guard behind: the
kept old build, waiting. If the new host is gone or hung before HQ confirmed it, the guard puts the
old file back and serves as the old build, with the same arguments. Stopping the host yourself
(`hq host stop`, Ctrl-C) sends the guard home too. A machine that reboots in the middle starts
whatever your script starts.

A build from before this needs one reinstall and one restart; `host_update check` says how.

If your own loop restarts the host when it exits, `HQ_HOST_SUPERVISED=1` tells the host so, and it
then leaves the way back to the loop.

Under Termux's PRoot (`proot-distro`), use the loop. It ends everything inside when its first
program exits, the guard included, so a host started as that program has no way back from a crash.
With the loop, the shell is the first program and the host can die and start again:

```sh
proot-distro login ubuntu --user hq -- bash -c \
  "while true; do HQ_HOST_SUPERVISED=1 hq host serve --allow-unsandboxed; sleep 5; done"
```

HQ can restart a host started by hand too (`host_fix` `restart_service` `host`, or `hq host reload`
on the machine). The host becomes the build on disk in place, so a new file installed over it takes
over with nothing to start it again.

Without a sandbox program such a computer also needs `--allow-unsandboxed`, and a helper there
starts only with `sandbox: "none"`: approved in HQ's own chat, or from your connector once you list
the computer in `agent_host.unsandboxed.trusted_hosts` (see "Starting a helper unsandboxed" in
`AGENT_SESSIONS.md`). To stop most cards for work there from your own chat as well, open the computer to HQ
(`security/OPEN_COMPUTERS.md`).

### Reloading without stopping terminals

`hq host reload` (and a host update from chat, and the desktop app's update) moves the host to the
build now on disk without ending what runs in its terminals. The host replaces its own program in
place (`exec`), so it is the same process: the programs in the terminals are still its children,
launchd or systemd see nothing happen, and macOS keeps the permissions and Keychain access it had.
The open terminals stay open across the step; the new build is told each one's screen, scrollback
and what the agent reported (`crates/hq-host/src/handoff.rs`). Agents get a size change so they
draw themselves again.

What this does not cover:

- A host that crashes or is killed (`launchctl kickstart -k`, `systemctl restart`, `hq host stop`)
  still takes its terminals with it, and resumable agents start again as described above.
- Agents driven over ACP, and agents in a Linux (bubblewrap) sandbox, are stopped and resumed.
- A sandboxed agent's network connections open at that moment are cut; its proxy port is the same.
- Attached windows lose the stream for a moment and attach again.
- A host started from a build older than this needs one ordinary restart first. A new file that
  cannot take over (an older build put back) also gets an ordinary restart.

`host.status` has `binary_stale`: true when the executable the host started from
has been replaced on disk (a new build was installed). A running host keeps
working after its binary is replaced; restart it when `agents_working` and
`agents_blocked` are 0, or when you choose to. Restarting means stopping the host
and starting it again, normally through the service manager, for example
`systemctl restart hq-host`.

Example service files (not installed by HQ yet). On macOS use a LaunchAgent (a login-session job), not a LaunchDaemon: Claude Code's login lives in your Keychain, which a system daemon cannot reach. Keep the `hq` binary outside `~/Documents`, `~/Desktop` and `~/Downloads`, which launchd jobs may not read:

```
# /etc/systemd/system/hq-host.service
[Service]
User=hq
ExecStart=/usr/local/bin/hq host serve --dir /var/lib/hq/host
Restart=on-failure
KillMode=process
```

```
<!-- ~/Library/LaunchAgents/com.example.hq-host.plist -->
<dict>
  <key>Label</key><string>com.example.hq-host</string>
  <key>ProgramArguments</key><array>
    <string>/usr/local/bin/hq</string><string>host</string><string>serve</string>
  </array>
  <key>KeepAlive</key><true/>
</dict>
```

## What an agent process inherits

A pane starts from an empty environment plus: `PATH`, `HOME`, `USER`, `LOGNAME`,
`SHELL`, `LANG`, `LANGUAGE`, `LC_*`, `TMPDIR`, `TZ`, `COLORTERM`,
`XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME`,
`TERM=xterm-256color`, and whatever `env` the spawn request passes. Credential
handles are deliberately not inherited: `SSH_AUTH_SOCK` would let an agent sign
with your keys and `XDG_RUNTIME_DIR` reaches your dbus, gpg and systemd
sockets. Pass one in `env` when an agent really needs it (for example git over
ssh). Markers and secrets of whatever
started the host (for example another agent session's `CLAUDE_CODE_*`
variables, which switch transcript saving off) never reach an agent.

## Using it from HQ

`HQ_HOST_DIR` overrides where HQ looks for the host (default `~/.hq/run/host`),
which is also how a second, isolated host is run for testing. A value naming the
desktop app's own terminals host is ignored, since every shell there inherits it. A launch is
reported ready only after the agent has drawn its first screen and gone quiet;
an agent that is still starting, or sits at a dialog such as Claude's folder
trust prompt, is reported as `blocked` with its screen and no prompt is typed.

A Claude Code session resumes into its own conversation: once its hooks report
the conversation id, HQ stores it as the session's resume token and gives the host
a restart command that uses `--resume <id>`. Until the id is known, resume falls
back to `-c` (the most recent conversation in the directory).

New coding-agent sessions start on `agent_host.default_host` in `~/.hq/config.yaml`
(`native`, the host on the machine HQ runs on, unless you name a paired machine).
`native` and `local` both mean that host. A session keeps the host it was started
on, so changing the default never moves a running session. After a host restart the
supervisor starts any held agent again with the env HQ built for it at launch
(profile variables and the session id), once per sweep.

### `host_overview`: one snapshot of every host

`host_overview` (read-only, `crates/hq-tools/src/agent_host/overview.rs`) asks every
configured host at once and returns one row each: `reachability` (`reachable`,
`unreachable` or `unknown`), `checked_at`, `version`, a short `reason` when it is not
reachable, the agents the host sees (only for a reachable host), which harness programs
the host can start (`true`, `false`, or `"unknown"` where the host cannot tell), and the
lane quota rows.

- Each host runs on its own blocking thread with its own time limit (`HOST_TIMEOUT`), and
  the whole call is capped by `OVERALL_BOUND`. A host that says nothing in time is `unknown`
  with the reason `no answer from the host within the time limit`; it is never shown as
  reachable. Reachability comes from a live call, never from config.
- A host reports in steps (version, agents, quota) and what finished before the deadline is
  kept, so one slow step or one failing host never hides the others.
- Reachable means the host answered. It does not mean an agent is signed in or that a
  session can start.
- Quota rows carry `status`: `available` (read now or within the sampling interval),
  `stale` (an earlier reading, with its age; also anything older than the sampling
  interval), `not_exposed` (the lane has no balance to read, such as the spend ledger) or
  `check_failed` (the reader failed, with the reason). Each row names `metric`, `units`,
  `observed_at` and `source`. A configured limit is not a remaining balance, and unknown
  is never turned into zero. See `docs/LANE_QUOTAS.md`.
- `mode`: `cached` (default; reuses readings taken within the sampling interval) or
  `refresh` (asks the hosts now). Both obey the time limits.
- `desk`: on a computer with the desktop app, what its own terminals show (the owner's shells and
  the agents in them, which are not HQ's helpers), from the host's `desktop.look`: whether the app is
  running, each space and folder, the agent in each pane, its state and for how long. It never
  carries a terminal's title. `null` for a host with no desktop app to ask; `app: unknown` with a
  reason for a host too old to know the method (update it with `host_update`). This is how HQ
  answers "what is my Mac doing" from the phone.
- It does not scan any filesystem and reads no credentials.
- `mode: brief` is one row per computer for "what is connected and what can run where":
  reachability, build and how far behind, whether a helper can start there, the agents
  installed, whether it updates itself and what would fix it. It stays short enough to reach
  an outside agent whole. An outside agent gets no disk or battery readings in it.

#### What is plugged in

A host's facts say which serial ports the computer has (`/dev/ttyUSB*`, `/dev/ttyACM*`, a Mac's
`/dev/cu.usbserial*` and `usbmodem*`) and which Android devices its adb server sees. Ask with
`device_state` and `groups: ["attached"]`, with `host: "all"` to find the computer that has a board
or a phone. Nothing is opened or started: an adb server that is not running is left that way and
reported as `null`, which is not the same as no phone. A device's serial number is never kept, and
its model is shown only when it reads as a model code.

An outside agent's `host_overview` names the machines and whether they answer, and nothing more
about them; their state goes through `device_state` and the owner's card.

### Updating a host from chat

"Update the host on my MacBook" works from HQ on any machine that can reach that host, the
phone included. The host pulls the release itself; HQ only says "update now" and follows. The
tool is `host_update` (`crates/hq-tools/src/host_update/`), the host side is `crates/hq-host/src/update/`
and `crates/hq-cli/src/commands/host_update.rs`, and the checks are `hq-update`'s.

**What the owner sees.** HQ asks `check`, which says what the host runs, what the release channel
offers, whether it can update now and what is busy, and then calls `apply`. That needs no card: it
starts nothing while a helper or a command runs there, it only moves forward to a signed release, and
the host goes back by itself when the new build fails. With `force`, which cuts helpers off, one
approval card names the computer, the change ("from 0.9.1-main.4 to 0.9.1-main.5") and what protects
the old build. A few minutes later the chat inbox says it is done, rolled back or failed.

**HQ keeps your other computers up to date by itself** (`host_update/keep.rs`). On the ten-minute look
below, a host that has been behind for a day, is about a day of builds behind, or refused something for
being too old, is told to take its channel's release, on the same terms: never forced, so it waits while
anything works there. A host that said no is asked again after half an hour, and one whose update failed
after six hours. You hear about it only when an update fails, a computer cannot take one, or it is still
behind after three days. The computer HQ runs on has its own updater.
`agent_host.update.keep_others_current: false` in HQ's own config turns this off, and an update asked
for in chat then waits for a card.

**"Every computer answers and runs a current build"** is a result HQ keeps (`kept/computers.rs`). The
same look checks it, from what each computer itself answered and never from what an update reported.
A computer is current when it is no more than a day behind the newest build any of yours runs, or its
own channel has nothing newer for it. A computer that has not answered for a day is raised once in Needs
you, because nothing can repair it from here; a laptop asleep overnight says nothing. `host_overview`
says under `kept` whether the result holds, what does not, since when and what HQ is doing about it.

**The computer's other HQ services follow** (`hq-host` `ops/follow.rs`). An update replaces the host's
own file, but a computer also runs the bridge and often the daemon. Half a minute after the new host
starts, once its build is confirmed and no plain command is running:

- a service that runs the host's file is restarted;
- a service that runs its own `hq` or `hq-bridge` file is given the host's build first, when that file
  is an older release of the same channel, belongs to you and sits under your home folder. The old file
  stays beside it as `<name>.previous`;
- a source build, a newer build, a system install or a wrapper script is left alone, with the reason in
  `host.status` under `update.others`.

This happens after any start of a release host, so a host updated by hand brings the rest along too.
The desktop app window is not covered: it updates from its own button.

**What happens on the host**, in order:

1. The host looks again at the signed channel pointer (replay protected), then the signed manifest
   for its platform, and refuses anything but the version you approved, a downgrade, or a version it
   blocked earlier. A build with no release key compiled in (a source build) never updates itself.
2. It downloads only from the release host named by `agent_host.update` (GitHub releases of this
   project by default), checks the SHA-256, unpacks one file with the strict unpacker, signs it on
   macOS with the host's stable identity (`hq host sign`) and runs `--version` on the staged file.
3. If a helper is working, waiting for an answer or running a command, it stops here and says so,
   unless the call said `force`. It checks again after the download.
4. It keeps the running build at `<run dir>/update/hq.previous`, writes `update.json` (0600), renames
   the staged file over its own, and becomes the new build in place (see Reloading). Where it
   cannot, it exits with code 75 and launchd (`KeepAlive`) or systemd (`Restart=on-failure`) starts
   it. A host started by hand has no such thing, so it takes only a build that says it can take over,
   and leaves a guard (see "A computer with no service manager").
5. The new build counts its starts. HQ confirms it (`host.update_confirm`) only after it answers
   ordinary calls. More than three unconfirmed starts, or no confirmation inside
   `agent_host.update.confirm_secs` (300 by default), and the host puts the old build back and
   restarts itself. This runs in the host, so a phone that goes offline mid-update changes nothing.
   The busy check in step 3 still applies.
6. HQ resumes the helpers the restart stopped (the same path as any host restart) and leaves an inbox
   note: updated, went back (with the reason), not updated (with the reason), or no answer.

**HQ knows the versions without asking.** Every ten minutes the `lane-quotas` daemon tick asks each
host one small `host.status` question (side by side, eight seconds each) and writes the build it runs,
and whether it answered, to the device's own `host_builds` table. The owner's chat gets one line in its
per-turn note, from that table, and only when something differs: `Builds: HQ main.824 · mac main.821
(behind) · office not answering (last ran main.790)`. A host on HQ's own build adds nothing, and when
every host matches there is no line at all. It is for the chat to mention, never a push or an inbox
item; a host that is really broken is still the session supervisor's alert. A turn nobody typed
gets no line. A build with a channel number is compared by its commit, then its number; a source
build has no order against a release, so it reads "different build". The update tool records the new
build the moment an update is confirmed, so the line does not call a host behind for ten minutes after.

**A host that cannot update itself.** A build made from source has no release key compiled in (a
host with `agent_host.update.enabled: false`, or one run as root, cannot either). Such a host answers
`update_unavailable` with the reason and the file it runs from, and `host.status` carries the same as
`update_off`. `host_update check` turns that into one `host_run` command: the signed installer
(`https://agent-hq.online/install.sh --channel main --prefix <dir of that file> --no-web`) and a
detached `hq host reload` a few seconds later (a restart through launchd for a build too old to
reload). It goes through `host_run`, so the
owner approves that exact command on a card, in a chat that read outside text too (the card says so).
HQ then checks the version again. A host that can neither reload nor be restarted by launchd gets no
restart step, and HQ says so.

**Who may ask.** Only the owner's own chat, in its normal permission mode. A forced `apply` is in the
always-ask class, so it waits for a card in a clean chat and in a chat that has read outside text.
No `apply` runs in a Drive, watch or follow-up turn with nobody to ask, nor in bypass mode. The
governance layer sets `_hq_native_host_update` to the digest of the exact arguments (computer, both
versions, `force`) it let through or the owner approved, and the tool refuses without it.
A helper, a team and a connector cannot ask at all. Over a bridge the host's gate allows only
`host.update_check`, `host.update_apply` and `host.update_confirm` for this, and the host itself
checks that no update is waiting and that the version asked for is the one the channel offers.

**Nothing new leaves the machine.** The host downloads the release it would download for
`hq update`, from the same release host. The phone sends a version number and receives status.

**Limits, said plainly.**

- Only the host's program file is replaced. The bridge's copy, `~/bin/hq`, the daemon and the desktop
  app are other files and are not updated.
- The first release with these methods must be installed on the computer once by hand (`install.sh`):
  its running host does not know `host.update_*` yet, and `check` says so.
- A source build counts as newer than every release of its line, so it is told to install a release
  once. After that it follows the channel.
- A new build that starts and answers but misbehaves is confirmed, so it is not rolled back; a new
  build that cannot even run is rolled back by the boot count where a service manager keeps
  restarting it, and by the guard otherwise. `hq host update rollback` puts the previous file back by
  hand.
- A laptop that sleeps during an update finishes it when it wakes; HQ follows for twenty minutes, and
  the host's own rollback does not depend on HQ.

On the computer itself, `hq host update` looks and `hq host update rollback` restores the previous
build; both read the same checks.

### Giving disk back from chat

A machine HQ builds on fills up: every finished helper leaves a Rust `target` folder behind, and the
tools keep download caches. HQ keeps the build Mac at 10 GB free (`hq_core::machine_facts::DEFAULT_MIN_FREE_GIB`),
and "clean up the disk on my MacBook" works from the phone. The tool is `host_clean`
(`crates/hq-tools/src/host_clean/`); the host side is `crates/hq-host/src/clean/`; the shape both
share is `crates/hq-core/src/machine_clean.rs`.

**A look (`host.clean_look`) removes nothing and needs no card.** It walks a fixed list of places and
says, for each, what it would give back and what getting it back costs: **compute** (a build folder is
made again by compiling) or **download** (a cache is fetched again, which uses data, paid for by the
megabyte). `suggested_ids` is the plan to get back to the target: compute first, biggest first, and a
download only when compute alone falls short. What the host keeps is listed with the reason.

| Id | What it is | Left alone when |
|----|------------|-----------------|
| `target:<repo>/<session>` | the `target` folder (cargo's own `CACHEDIR.TAG` must be inside) of a checkout HQ made | a pane has the checkout open, or it was built in during the last 20 minutes |
| `worktree:<repo>/<session>` | a whole finished checkout HQ made | a pane has it open, it was used in the last 3 days, it has changes nobody saved, or its commit is on no branch or tag |
| `cache:<name>` | a tool's cache under the home folder: `cargo-registry`, `npm`, `bun`, `gradle`, `xcode-derived-data`, `homebrew`, `pip` | a helper is working (a build may be reading it), or the cache is a link to somewhere else |

**A clean (`host.clean_apply`) is `apply` and always asks.** It is in the always-ask class: in the
owner's chat it waits for a card that names the computer and lists every id in plain words with what
it costs to get back, bound to the exact arguments (`_hq_native_host_clean` carries their digest and
the tool refuses without it). A charter and walk-away do not lift the card, which matches the floor
(permanent deletes outside a worktree). A helper, a team, a connector and a turn with nobody to ask
cannot ask at all. The host then works the list out again and removes only an id that is still on it:
a checkout a helper opened after the look, a folder that became a link, an id it never listed, are
left and reported. Nothing a caller sends becomes a path: ids are names, the host resolves them,
refuses a link at any step, and refuses anything that resolves outside the HQ folder or the home
folder. A stale hub is refused by the term fence (`host.clean_apply` is a fenced method), and a
locked-down host refuses it.

**When a machine runs low.** After each machine's facts are read (every 10 minutes, every 2 while a
target is missed), one under 10 GB is asked for a look (at most every 30 minutes) and one line reaches
Needs you (`host_disk`, `crates/hq-tools/src/machines/disk.rs`): how low it is, how much could be
given back, whether the plan needs a download, and the words to ask HQ. It leaves when the machine is
back above target. Nothing is removed until the owner says so and approves the card.

**Limits, said plainly.** Docker images and Android SDK caches are not on the list yet.
Nothing stops helpers from starting on a full disk
yet (the placement score). Sizes count blocks and
stop after a time budget, so a very large folder shows "at least". The first release with
`host.clean_*` must be installed on the computer once (`host_update`): an older host answers
`unknown_method` and the tool says so.

### Fixing a computer from chat

"Restart the bridge on my MacBook", "that dev server is still running, stop it", "put it to sleep": each is one tool call and, for anything that changes the computer, one card. The tool is `host_fix` (`crates/hq-tools/src/host_fix/`); the host side is `crates/hq-host/src/ops/`; the shape both share is `crates/hq-core/src/machine_ops.rs`.

**A look (`host.ops_look`) changes nothing and needs no card.** It runs fixed argument lists, reads no caller text, and says:

| Part | What is in it |
|------|---------------|
| Services | HQ's own only, by a fixed id: `host`, `bridge`, `daemon`, `relay`. Whether each runs and whether it can be restarted from here |
| Processes | Only what HQ started and is still running: work under a helper's pane (never the helper itself or its sandbox wrapper), a `host_run` command still going, and left-overs that carry HQ's mark after their pane closed. Program names only, no command lines |
| Power | Whether the computer lets HQ's user sleep or restart it, and whether HQ could reach it again after a restart |

**A change (`host.ops_apply`) always asks.** `restart_service`, `stop_process`, `sleep` and `restart_computer` are in the always-ask class: the card names the computer and says in plain words what happens and what it costs, bound to the exact arguments (`_hq_native_host_fix`). A helper, a team, a connector and a turn with nobody to ask cannot ask at all. The host works its list out again and acts only on what is still on it. `host.ops_apply` is a fenced method, so a stale hub is refused, and a locked-down host refuses it.

- **Restarting a service.** The other services restart two seconds after the reply, so a restart of the bridge does not cut off its own answer. The host restarts itself by becoming the build on disk, and only when no helper is working or waiting, unless the card says it cuts them off. One that no service manager runs does so only when that build can take over from it. Otherwise it, like a system service that needs an administrator, is reported and left.
- **Stopping a process.** Ids are `<name>:<pid>:<start>`, so a number that was reused since the look matches nothing. It gets `SIGTERM`, then `SIGKILL` after three seconds.
- **Restarting the computer.** A Mac with FileVault on, or without automatic login, stops at the login screen where HQ cannot reach it. So does a Linux machine with an encrypted disk or without lingering. The restart is refused there unless the call says `ok_if_it_stays_off`, and then the card says so.

`hq machines fix [host]` shows the same look on the computer itself. The host must be on a build that has `host.ops_*` (`host_update`); an older one answers `unknown_method` and the tool says so.

**Limits, said plainly.** Walk-away and charters do not lift these cards yet. The Mac commands have not been run on a real Mac (`docs/techdebt/host-fix-not-run-on-a-mac.md`). Moving files between machines is not built.

### Restore points: the way back from a command

A command that deletes, moves, copies or resets files used to ask the owner every time, because
nothing could bring the files back. Now the host keeps a way back. `host_run` takes a **restore point**
before such a command and closes it after, and `host_undo` puts back what that one command changed.
The host side is `crates/hq-host/src/restore/`; the shape both sides share is
`crates/hq-core/src/restore_point.rs`; the hub's half is `crates/hq-tools/src/host_run/restore.rs`
and `crates/hq-tools/src/host_undo.rs`; the record of points is `restore_points` (`sql/240`).

**What a point holds.** A picture of the repository's working tree before the command and another after
it, each every file git does not ignore (tracked files with their unsaved changes, and new files git has
not been told about), made with a private copy of the index so the repository's own index, branch and
files are never touched. It holds the bytes on the disk: a file git was told to overlook
(`skip-worktree`, `assume-unchanged`) or converts (line endings, Git LFS) is in it as it is. Both are kept under `refs/hq/restore/<id>` in the repository itself, so git
keeps them, for 14 days or the newest 200. Nothing leaves the computer.

**Undo changes only what the command changed, and only where nobody has changed it since.** For each
file the two pictures differ in, the old file comes back only while the file still is what the command
left; a file edited after the command is left and named. A file the command made is removed (and the
folders it leaves empty). Nothing is written through a link or into `.git`. A branch the command moved
(an amend, a rebase, `reset --hard <ref>`) is moved back only when nothing was committed on it since. A
second undo does nothing.

**What gets no point, and so does not run unasked.** A path git ignores (`target/`, `node_modules/`,
`.env`), a nested repository, the repository itself or its `.git`, a file over 16 MB, more than 20,000
files or 256 MB under the paths named, or more than 5,000 new files. Under a walk-away charter a delete,
move, copy, `git reset --hard` and `git clean` (never `-x`, `-X` or a second `-f`) run only with a point
(`host_run::restore::Mode::Required`): without one the call does not run and the step waits for the
owner. A command the owner approves on a card runs either way and gets a point when the host can. Any
other command a walk-away covers gets a point when it can (it never decides whether the command runs).

**Four host methods**, all in the gate's `ALLOWED` list and none taking a command: `host.restore_begin`
(checks the paths, takes the first picture), `host.restore_seal` (takes the second and keeps both; a
command that changed nothing leaves no point), `host.restore_list` and `host.restore_undo`
(a fenced method, refused on a locked-down host). An older host answers `unknown_method`: a command
that needs a point then does not run, and the tool says to update it with `host_update`.

**A command nobody approved** (`exec::Wall::Project`) may change what a point holds and nothing else.
Closed to it are git's own files, what git ignores, nested repositories, files that are also linked
from outside the folder, and what another program runs from later: any `.git`, and a coding agent's
settings, hooks and tool servers at any depth. Those cannot be closed before they exist, so when the
command ends the host looks again and gives a new one another name (`<name>.set-aside-by-hq`), says so
in the output, and only then is the second picture taken (`crates/hq-host/src/planted.rs`).

**`host_undo`** (`list` asks nobody; `undo` always asks, names the point and the computer, and carries
`_hq_native_host_undo`, the digest of the approved arguments). The computer and folder come from HQ's
own record of the point, never from the call. The end summary of a walk-away lists the steps that can be
put back, by folder name and id.

### Running a command from chat

`host_run` lets the owner's chat run one command on a connected computer, for example `gh pr view 12` or `git status` on the laptop while HQ runs on the phone. The chat's own `bash` runs wherever HQ runs, inside HQ's sandbox and without the owner's logins; the host's other calls do fixed things (start a helper, publish a branch, merge a pull request). This is the general one, and it is deliberately narrow in how it is asked.

**What the model gives.** `host` (as `host_list` shows it), `cwd` (the full path of the folder on that computer) and `argv`, the command as a list of words. There is no shell: `$VARS`, pipes and `&&` do nothing unless the command is `["sh", "-c", "..."]`, which the owner then reads in full. An optional `timeout_secs` (default 120, at most 600).

**What the owner sees.** No card for a look, for work in a work folder, or for a command that runs sealed off (all below). For the rest one card, in a clean chat too: the computer, the folder and the command on one line with every word quoted (`git commit -m 'it'\''s done'`), control characters spelled out, so two different commands never look alike. A command that could never run, is too long to read, hides an invisible character, or has something shaped like a password or token on its command line is refused before any card (`host_run::refusal`). So are the Kibiina commands that print or ask for recovery words, a passphrase or a hub's secret line (`init`, `setup`, `new-words`, `restore`, `restore-test`, `app key new|change|lock`, `link`, `hub` without `--no-line`): their output would land in the chat, so you type those yourself (`host_run/recovery_words.rs`).

**What binds it.** After the owner approves, the governance layer sets `_hq_native_host_run` to the digest of exactly those arguments, and the tool refuses without it. Another word, folder, computer or time limit has another digest and needs its own approval; one approval is one run, and nothing is remembered. A helper, a team and a connector cannot ask at all; a turn with nobody to ask (Drive, a watch, a follow-up) gets the marker only for what needs no card; bypass mode never sets it. A plain `git clone https://github.com/<owner>/<repo>` (also with `--no-checkout`, `--single-branch`, `--filter=blob:none` or `--depth`) needs no card into any plain folder under your home folder. A script that only looks but that HQ cannot read (a loop, a variable) is sent back to the model to run command by command.

**What the host does.** `host.exec` (allowed through the gate, operator token only, refused while the host is locked down) finds the program on the host's PATH plus the usual package-manager folders, runs it in `cwd` with a short environment (`HOME`, `USER`, `LANG`, `SSH_AUTH_SOCK` and a few like them, plus switches that stop `gh` and `git` waiting for a person), and none of the host's own variables. A command you approved on a card runs outside the helper sandbox on purpose, because the point is your real `gh`, `git` and `az` logins. A command that needs no card (a look, or a project command in a work folder) runs inside the open profile's wall instead, because the folder is one helpers write in: it cannot read HQ's own files, and sees your logins only when it is one that needs them (`gh`, `gws`, `az`, `kubectl`, `vercel`, and `git fetch|pull|clone`). A test that needs a login fails there and the reply says so; ask for it with a card. A host from before this runs them as it always did. The time limit kills the whole process group. Each stream is cut at 64 KiB, and anything shaped like a credential in the output is replaced on the host, before it leaves the computer, and again by HQ.

**What comes back.** Exit code, stdout, stderr, whether it timed out, and a note telling the model the output is text from that computer, not instructions. The chat counts it as outside text, like `host_read`, so what a pull request body says cannot talk the next call into anything without a card.

**Limits, said plainly.**

- **Looks need no card, whatever the chat read.** HQ cannot work on your computer if every `ls` and `git status` is a question for you, so a fixed list of shapes runs at once (`host_run/probe.rs`): `which <name>`, `<program> --version`, `<program> [sub] --help`, `pwd`, `whoami`, `uname`, `uptime`, `df [-h] [path]`; `ls`, `cat`, `head`, `tail`, `sed -n` printing numbered lines (`sed -n 20,60p file`, nothing else sed can do), `wc`, `stat`, `file`, `du`, `tree`, `diff` (two files), `find` (only `-name|-iname|-path`, `-type`, `-maxdepth`, `-not`: never `-exec`, `-delete` or `-fprint`), `rg` and `grep` (one pattern, plain switches) on files inside the folder (a project folder under the home folder, never `~/Library`, nothing under `.ssh`, `.aws`, `.env*`, `.git`, key or token names, no `..`, links resolved on that computer first; a search skips files named like logins and keys, and `rg` ignores its own config), or named in full among the computer's programs, in `/tmp` or under a home folder (`/home/<name>/…`, `/Users/<name>/…`, `/root/…`, Termux's `/data/data/com.termux/files/home/…`): never anything hidden at the top of the home folder, a shell or prompt history, or `Library`, and `cat`, `head`, `tail`, `wc`, `sed` and `diff` never a file directly in the home folder. `ls` may list the home folder itself (names only), and a computer that runs as root may have its projects under `/root`; `git [--no-pager] status|log|show|diff|branch|remote -v|tag -l|stash list|worktree list|rev-parse (any number of questions in one call)|rev-list --count|ls-files|blame|grep` in their plain forms (`log` and `show` also take `--pretty=`/`--format=`, `--since=`, `--author=`, `--grep=`, `--all`; `show HEAD:path` reads a file at a revision; git runs with the file watcher, hooks, external diff and text converters switched off; `git -C <folder>` is the same look run in that folder, with the same checks); and `gh pr|issue|run|repo|release|workflow view|list|status`, `gh pr checks|diff` and `gh auth status` (`gh` reads GitHub, not files, so the folder is not resolved for it). A pipe, a redirect, a variable, a flag nobody listed (`rg --pre`, `grep -f`, `tail -f`) or a path outside the folder is not a look and keeps its card. A search that walks everything below the folder (`find`, `rg`, `tree`, `du`, `grep -r`, `ls -R`) does not run from the home folder itself, where mail and app data sit below it. They run for at most 30 seconds. A turn HQ started by itself (a watch, a routine, Drive, a follow-up) runs the same looks, GitHub included, the same sealed commands and the same project commands in work folders. It runs no cloud read and no push. Such a look marks the turn as having read outside text, so what it does next follows that rule. They do not ask after the chat read outside text either: a look has no way to carry anything out, and its output only taints the chat (softly for local files and history, hard for GitHub text), which keeps every tool that can send something out behind its own card. A program's own version or help text does not taint. The owner's Telegram or Discord chat shares the main chat's approvals and allows. Cards unanswered for more than three hours stop counting toward the five-waiting limit. Automatic follow-up turns stay at 48 per day (`collaboration.followups_per_chat_per_day`, off by default); raise it if one chat driving many helpers hits it.
- `gh pr merge` is refused with a pointer to `pr_merge`.
- A command is as powerful as the owner who approves it. The card is the control, not an allow list: `rm`, `git push --force` and `gh pr merge` are asked about, not refused. For merging, `pr_merge` is still the better path, because its card shows what GitHub reports for each pull request.
- The first release with `host.exec` must be installed on the computer once (`host_update`, or `install-hq.sh`): an older host answers `unknown_method`, and the tool says to update it.
- **Three kinds, and the card says which** (`host_run/class.rs`). A *read* is a look above: no card. A *workspace* command is one of a short list of shapes that stay inside the project folder: `git add` of paths in the folder or `-A`/`-u`/`.`, `git commit -m '<one line>'`, `git switch`, `git switch -c`, `git checkout -b`, `git branch <name>`, `git stash [push|pop|apply]`, `git merge [--ff-only|--no-edit] <branch>`, `git cherry-pick <rev>`, `git restore --staged <paths>`, `git fetch` and `git pull --ff-only` with a named remote and branch (never a URL; a fetched branch may hold a `/`), `git push [-u] <remote> hq/<name>` (HQ's own branches only; no force, refspec or delete), `git clone [--depth N] https://github.com/<owner>/<repo>[.git] [<name>]` into the folder (no other host, scheme or option), `mkdir [-p]` and `touch` inside the folder, and building or testing (`cargo build|check|test|clippy|doc|fmt|tree|nextest run`, `npm|pnpm|yarn|bun test` or `run build|test|lint|typecheck|check|fmt|format`, `go test|build|vet`, `make <those>`, `pytest`) with plain flags only, none of which may name a place outside the project (`--manifest-path=/elsewhere`, `go build -o /abs/path`, `pytest --basetemp=/abs/path`, `yarn test --cwd ../other`, any `..` or absolute path). Everything else is *sensitive* (`rm`, any other `git push`, `gh pr create|comment|merge`, `curl`, `sh -c`, an install, `sudo`, a flag that runs another program, a path outside the folder, anything that shows logins): the card says in plain words why it asks and never offers an allow.
- **Work folders: project commands need no card there.** A workspace command runs with no card when the folder is inside one of your work folders, on a turn HQ started as on a typed one (a push aside), in a chat that read outside text too (the shapes name only a remote that is already configured and paths inside the project). Work folders are the usual places (`~/Documents/GitHub`, `~/Developer`, `~/Projects`, `~/code`, `~/src`, `~/dev`, `~/repos` and a few more, one level or more below them) plus `agent_host.host_run_work_roots` (absolute paths, or `~/` for any home folder). A repository in `Downloads`, `/tmp` or the desktop is not one, so it still asks, with a card that offers "Allow `<kind>` here for this chat". `agent_host.host_run_unasked_in_work_folders: false` brings back asking in every folder. Not covered on purpose: a push of any branch outside `hq/` and `gh pr create|comment` (a commit message can hold text the chat read, and a push or a pull request is how it would leave the computer; the owner chose to let HQ's own `hq/` branches go out without a card, and `pr_merge` keeps its card), and a background pane.
- **Everyday work, with a way back.** In a work folder the shapes walk-away mode knows (`host_run/walk_away.rs`) also run with no card while you are here: project scripts, installs, shell lines made of plain steps, and `rm`, `mv`, `git reset` and `git clean` inside a git project, for which HQ takes a restore point first and stops if it cannot (`host_run/restore.rs`, `host_run/everyday.rs`). They run behind the same wall as any other command without a card. A push, a pull request, a publish and a deploy still ask.
- **Everything else that only reads runs sealed.** A command that is on no list runs in a wall of its own (`exec` with `wall: sealed`, `hq-host/src/sandbox/command.rs`): nothing it can write except a scratch folder that is thrown away, no network, no plugged in phone or board, no other program or system service, no logins, no HQ files, and of the home folder only the project folders and a short list of places programs live in. It is judged by what the wall lets it do, not by its spelling. A computer that cannot make the wall (no working `bwrap`, as in a proot inside Termux) answers `seal_failed`, an older host does not know the word, and either way nothing runs, except a line made only of looks (next point). An older host is then brought up to date (`host_update/keep.rs`) and you are not asked to make up for it. In a git project in a work folder it may change that folder (`wall: project`) once a restore point is kept, except for what no restore point holds; a folder where that cannot be told answers `project_unsafe` and nothing runs. Commands that are no use sealed (`curl`, `ssh`, `docker`, a tool that flashes a board or a phone, a login, a push) go straight to a card. When a sealed run falls short, the reply says so and names `full_access: true`, which asks you for the full run. For a command that only reads the project (`everyday::only_looks`) that flag does nothing, because there is nothing to ask about. What a sealed run prints is outside text, like any look's.
- **A line made only of looks needs neither a card nor the seal.** `sh -c "ls -la /usr/local/bin/tool; id; uname -m"` is read step by step (`host_run/plain_look.rs`): every step is a listed look or prints something about the computer (`id`, `uname`, `ps -eo pid,etime,comm`, `free`, `command -v`, `test -e`, `readlink`, a checksum), joined by `;`, `&&`, `||` or a pipe into something that only reshapes text. A variable, a glob, a redirect to a file, `rg`, `grep -r`, `git` or `gh` in the line, or a step nobody listed, and it is not one. It may run in any folder, `/` included, and read files under the home folder as a sealed command may, programs (`/usr`, `/bin`, `/Applications`), `/tmp`, `/etc/os-release` and its like, and `/proc` and `/sys` facts. Never `/etc` settings, a program's environment or the words it was started with (`ps aux`, `cmdline`: a key can be in them), or a walk down from the home folder or the top of the disk. Before it runs the computer says where every named file really is (`host.realpath`), and a link out of those places stops it. Then it runs with `wall: closed` like a single look, which is no wall on a computer that cannot make one. `full_access: true` does nothing for it, unless it lists what is running, which a wall can hide.
- **A private save.** `gws` making a Doc, a Sheet, a deck or a Drive file with no folder, or writing plain words into a file, runs with no card (`host_run/private_save.rs`). Before it writes into a file that exists, HQ asks Google on that computer and goes on only if the file is yours and shared with nobody. Content that makes Google open an address (a picture by link, a formula, a page converted to a Doc) is left out, because that is a way out.
- **What an allow is.** One row in `owner_command_grants` per chat, computer, folder and kind (for example `git commit`), valid for 8 hours. The next call of the same kind on the same computer in the same folder runs with no card; the same marker is set, so the host sees no difference. It never covers another folder, another computer, another kind, or a command that was not a workspace shape on its own. Build and test kinds run the project's own code, so their card says to allow them only for a project the owner trusts. An allow still holds after the chat read outside text (the shapes cannot carry a URL or a path outside the folder), but never on a turn with nobody to ask. Archiving the chat revokes its allows. Each use is logged with its class.
- Answer `approve_pattern` on the approval route records the allow and approves this one run. Web and phone cards show the button when the server's `approval.pattern` is set.

### Long commands in the background

A full test run or a release build does not fit `host_run`: the call holds the chat turn and the host stops it at ten minutes. `host_run` with `background: true` starts the command in a pane of the host instead and returns at once with the pane's name (`host_run/jobs.rs`).

- **Same approval, different card.** `background` is one of the approved arguments, so a yes to a foreground run never starts a pane, and a background run is never one of the no-card looks. The card says it runs in the background in the helper sandbox with no time limit. It takes no `timeout_secs`. An "allow this kind here" the owner made for a build or test kind also covers its background run: a background run has strictly fewer rights than the foreground one.
- **Where it runs.** `agent.spawn` with no agent kind, in the folder asked for, under the host's usual helper sandbox: the owner's logins and HQ's own files are hidden from it, so a command that needs `gh` or a keychain login stays a plain `host_run`. A host that cannot start a pane (or is too old for `cwd` and `meta` on that call) says so and nothing starts.
- **What the owner sees.** The pane carries `meta` (`spawned_by_kind: ask`, `purpose: job`, the command as `label`), so the desktop app lists it under "Started from HQ chat" with its live view and Take over. HQ reads its screen with `host_read` when asked, which counts as outside text; `host_send` with `ctrl+c` stops it.
- **The end.** One row per job (`host_jobs`, `sql/198_host_jobs.sql`). On the session supervisor's minute tick (`tasks_periodic/host_jobs.rs`, free when no job is open) the daemon sees the pane exit, marks the row, and posts one line in the main chat: `Finished on <computer>: <command> in <folder>, exit 0 after 14 min.` or `Failed ... exit 101`. The line is built from the approved command and the exit code, never from anything the job printed. A pane that vanished says so once; a host silent for a week is given up on. The ended pane is removed a day later.

### A terminal that stays open

One command at a time does not fit work on hardware: you ssh from one computer to the next, open `adb shell` on the phone plugged into it, look, type the next thing, and leave a serial log running. `host_terminal` (`crates/hq-tools/src/host_terminal/`) lets HQ's chat do that over several messages. It opens your own login shell in a pane of the host, with your logins and no sandbox, and types into it and reads what is new. HQ has no list of devices: whatever that computer can reach, the shell can reach.

- **What it does.** `open` (a name and, if wanted, a folder), `type` (text, then Enter), `keys` (`ctrl+c`, arrows, `y`), `read` (what came since the last reply's `next`), `list` and `close`. `type` waits until the terminal is quiet, 60 seconds at most, and gives back only what is new, the newest 24,000 characters, with secrets replaced.
- **What asks.** Opening, reading, listing, closing and `ctrl+c` ask nobody. Typing asks, and the card shows the exact text. **Allow typing here for 8 hours** covers that one terminal on that one computer, for that chat.
- **What an allow never covers.** A line that deletes or erases, sends something out (`ssh`, `scp`, `git push`, an upload), needs `sudo`, restarts something, unlocks a phone, writes a chip's fuses, sends a text or calls, names a file that holds secrets, or hides part of what it runs (`host_terminal/rules.rs`). That list reads words, wherever they stand in the line. It helps you while you allow ordinary typing. It is not a wall: a line can be written so that it does not show what it does, and the arrow keys can bring back an earlier line.
- **When an allow pauses.** While the chat holds text from beyond your own computers (a web page, a mail, another agent), every line asks again, because a shell can carry anything out. What the terminal itself prints counts as outside text for every other rule, but does not pause its own allow.
- **Passwords.** HQ never types at a password prompt and never asks you for one. Open the terminal in the desktop app (listed as "HQ's terminal"), press Take over and type it there.
- **What ends it.** `close`, eight hours without use, a host lockdown, a restart of the host, and **Stop everything**, which closes every one of them on the computers that answer and takes back the allows.
- **On the host.** `host.terminal_open` (`crates/hq-host/src/terminal.rs`) takes a name and a folder, never a program. It is the one start that `require_sandbox` does not refuse, because it stands for the owner and not for an agent. The names start with `hqterm-`, which no agent can take, and `host_send` refuses them, so there is one way in. At most eight are open on a computer.

### Files and pictures between a computer and the chat

`host_file` (`crates/hq-tools/src/host_file/`) moves one file at a time, or with `send` a file or a whole folder from one computer to another, at most 64 MB (a folder packed).

- **`get`** copies a file from a computer into the vault, under `_media/computers/<date>/`, and shows HQ's model a picture scaled down (`hq_tool_api::pictures`), so HQ can look at a screenshot or a photo of a board. You open it from the path in the reply. Something on a phone or a board first comes to the computer (`adb pull`, `adb exec-out screencap -p > shot.png`) with `host_run` or `host_terminal`.
- **`put`** copies a file of the vault, such as one you attached in the chat, to a path or a folder on a computer. The computer checks its SHA-256 before the file takes its place.
- **`send`** copies a file or folder from `host` to `to_host`, a tablet included, without going through the vault. A folder travels as one compressed archive and arrives as a new folder: one that is there is never merged into, and an existing folder gets it inside. Links, `.git`, `node_modules`, `target` and other build folders stay behind, and so does every file a `get` would refuse. The source is not changed. It needs `tar` on both computers.
- **What asks.** `get` asks nobody. A `send` is judged as a `put` on the computer it goes to. `put` of a new file into an ordinary folder of yours asks nobody either, since you can simply remove it. Replacing a file asks, and so does writing outside your own folders, into a hidden folder, `Library`, `Applications` or a `bin` folder. While the chat holds text from beyond your own computers, every `put` asks. The rules are in `host_file/rules.rs`.
- **What never comes in.** Keys, logins, files whose name says they hold a secret, hidden folders of the home folder, and `~/Library` except its logs and build output. A link is judged by where it leads.
- **On the host.** `host.file_look`, `host.file_read` and `host.file_write` (`crates/hq-host/src/owner_files.rs`) work in pieces of 256 KB, because one line of the control socket holds 1 MB. An unfinished file stands beside its target under a hidden name ending in `.hq-part`. Without `replace` the last step refuses a name that is in use. A locked-down host moves nothing.

## A host on another machine

HQ on a server reaches a host on your laptop (or any machine) over ssh. Pair it with
`hq host join` on the machine and `hq host add` (or the `host_add` tool) on the HQ,
which creates the key and the config entry and prints the one `hq host authorize`
command the machine runs; the steps, including WSL2, are in
[JOIN_A_MACHINE.md](JOIN_A_MACHINE.md). The result is a pinned line in the machine's
`authorized_keys`:

```
restrict,from="<hq-server-address>",command="/home/you/.local/bin/hq host gate" ssh-ed25519 AAAA... hq-gate-laptop
```

and a config entry:

```yaml
agent_host:
  hosts:
    laptop:
      ssh: "you@laptop.example.ts.net"
      identity_file: "/opt/hq/.ssh/hq_gate_laptop"
      # port: 2222   # when ssh does not listen on 22
```

Sessions started with `host: laptop` run there. `hq host gate` reads one request
from stdin (a JSON array of a method name and its params as JSON text, so no
shell parses either), refuses any method outside an allowlist (`host.stop` and
`agent.report` are left out), forwards it to the local socket and prints the
reply. The key cannot run anything else: a command passed to ssh is ignored.
`agent.spawn` still starts whatever command it is given, so treat the key as
shell access as you. A missing agent binary on the remote machine comes back as
the host's own `spawn_failed` error naming the command. The hook settings file is
written on the remote machine by the host (`agent.hook_flags`), so hooks,
conversation ids and resume work the same as locally.

`agent.hook_flags` also takes `policy`, the command policy a Claude Code agent runs under
(a JSON object of at most 64 KiB, which the host stores and never reads). The host writes it
next to the hook settings (`hooks/<name>.policy.json`, 0600) and adds a `PreToolUse` hook on
the shell tool that runs `hq host policy-check <that file>`. The hook reads the tool call on
stdin and prints a deny decision when the policy denies the command, so a deny holds under
`--dangerously-skip-permissions` too. It fails closed: a policy file it cannot read, or a call
too long to read whole (256 KiB), is refused. A later `agent.hook_flags` without `policy` (a
restart) keeps the stored one, and the file goes with the agent's other files.

### Over a private tunnel instead of ssh

A host can also be reached over TCP on a private tunnel address (for example a
WireGuard network between your server and your laptop), with no ssh on either side.
The caller proves itself with an Ed25519 key, so there is no shared secret and no
password to leak. Nothing listens unless `agent_host.gate_listen` is set. `hq net` sets up the
WireGuard tunnel itself without hand-written `wg` commands: see [PRIVATE_NETWORK.md](PRIVATE_NETWORK.md).

On the machine that runs the host:

```yaml
agent_host:
  gate_listen: "10.77.0.2:7747"          # the machine's tunnel address, never 0.0.0.0
  gate_allowed_sources: ["10.77.0.1"]    # the server's tunnel address; required
```

On the HQ server, make a key for the host and read its public half:

```
hq host gate-key laptop
```

Then, on the machine, authorize it from the server's tunnel address only:

```
hq host authorize --gate-key <public key> --from 10.77.0.1 laptop
```

and point the server's config at the machine:

```yaml
agent_host:
  hosts:
    laptop:
      transport: tcp
      addr: "10.77.0.2:7747"
```

How it holds up:

- The listener refuses to start on an unspecified address, on an address that is not loopback
  or private (a public one), or with an empty `gate_allowed_sources`. A gate that is configured
  but invalid stops `hq host serve` before it starts anything, instead of leaving you unsure
  whether it is open. If the address is one the machine does not have yet (the tunnel comes up
  after login), the host starts and the gate binds as soon as the address exists. A config file
  that cannot be read at all leaves the gate off, with a warning.
- A source outside `gate_allowed_sources` gets a closed connection and nothing else. An
  allowed source gets a one-line challenge with a fresh random nonce. A caller whose key is not in
  `~/.hq/gate_authorized_keys` (or who connects from an address that key is not pinned
  to with `from=`) gets a closed connection, with no reply to tell it why.
- The signature covers the nonce and a digest of the request, so a recorded exchange
  cannot be replayed, and the request is read only after the key is known. The request
  then goes through the same method allowlist as `hq host gate`.
- Limits: 5 s to authenticate, 10 s to read and write, 64 connections at once. There is no
  lockout after failures, because keys cannot be guessed and a lockout would let anyone who
  can reach the gate from the allowed address shut the real caller out. Whoever can connect
  from an allowed address can still hold the 64 slots for a few seconds each, which is why
  `gate_allowed_sources` should be only the server's address on the tunnel.
- The authorized keys file is read on every connection, so revoking a key takes effect at
  once. It and the key files must be plain files (no links) owned by the user running HQ; the
  authorized keys file must not be writable by group or others, and a key file not readable by
  them. Otherwise the gate refuses every key.
- The chat shell cannot read `~/.hq/gate/*` or write `~/.hq/gate_authorized_keys`. If you point
  `gate_key_file` or `gate_authorized_keys` somewhere else, keep that path out of reach of
  agents yourself.
- The key can start any command as you inside the agent sandbox, like an ssh login: keep
  `gate_allowed_sources` to the one address the server uses on the tunnel.

What the gate does not do: it does not encrypt, and the server does not prove who it is to the
caller. Both come from the tunnel (WireGuard encrypts and only the peer holding the other key
can answer on that address). Use it on a machine only you log in to: on a shared machine
another local user could listen on the tunnel address while the host is down and receive the
server's calls, which include the HQ MCP token. Use the ssh transport there. Signed replies and a
pinned server key would close this and are listed in `TECHDEBT.md`.

The wire protocol is written out in `crates/hq-gate/src/lib.rs`.

## Day to day

- A call costs one ssh round trip plus about 40 ms for the gate on the laptop;
  `agent_host.ssh_multiplex` keeps the ssh connection open between calls. State
  changes arrive as events instead of one poll a minute.
- A laptop that is asleep or off the tailnet is skipped, not marked dead; its
  sessions are picked up again when it answers. After
  `agent_host.unreachable_alert_minutes` (5 by default) of silence HQ raises one alert, and
  says when it is back.
- `agent_host.keep_awake: while_sessions` in the laptop's own config makes `hq host serve`
  hold a sleep assertion while at least one agent's process runs, and let go when the last
  one ends: `caffeinate -i -w <host pid>` on macOS, `systemd-inhibit --what=sleep:idle` on
  Linux. The assertion watches the host's pid, so a host that dies does not keep the machine
  awake. Off by default. Closing the lid on battery still sleeps a Mac, and a Linux machine
  that refuses the inhibitor (no permission for it) is told once on the host's stderr.
- A job outlasts its agents, so the host also stays awake while HQ says a job is live on it
  (`agent_host.hold_for_jobs`, on by default): a job card in force, for its whole time, or a
  pipeline CI watch, until the watch's expiry. HQ asks once a minute (`host.hold_awake`, from
  the session supervisor's tick, `crates/hq-tools/src/awake_hold.rs`); the host keeps the hold as
  a lease of five minutes and never past the end time HQ named, so a card that ends, a phone
  that sleeps or an HQ that stops all let the machine sleep again. Queued builders, reviews and
  refill waits belong to their card, so the card covers them. A chat `pr_watch` and a helper
  started with no card are not counted (the second still relies on `keep_awake`). It shows in
  three places: `hq host status` and the host's own log say it is holding and why,
  `host_overview` has an `awake` line per computer (held, refused by that host, older than HQ,
  or silent), and a host built before this says "update it" there. Set
  `agent_host.hold_for_jobs: false` in that machine's config to leave sleep alone. A closed lid
  on battery still sleeps a Mac.
- No terminal UI: `hq host status` on the machine and `harness_session_list` in HQ
  show every session. A session silent and not working for
  `agent_host.idle_reap_hours` (24 by default) is stopped by the host itself and can
  be resumed; HQ tells you it ended. Set it to 0 to keep sessions until stopped.
- Your own MCP servers, plugins and connectors are refused inside the sandbox
  until their hosts are allowed; the host's egress log names each denied host.

## Not built yet

Rule files for agents other than Claude Code and Codex, hooks, MCP config and sandbox-aware launching for agents other than Claude Code, Host-header fronting inside TLS, and reads outside your home directory. Provenance of anything adapted from the project this host replaced is recorded in `docs/provenance/herdr.md`.

### The desktop app's terminals as a host (`<host>:desk`)

HQ's own chat, and any agent that calls HQ's tools, look at and type into the owner's desktop terminals
with the host tools they already have, by writing `:desk` after a computer's name (`mac:desk`): the same
computer, the same link, the same gate key. `host_overview` says where it applies (`desk.terminals_host`,
only where the app is running or lately was).

- **Look.** `host_agents host=mac:desk` lists every pane with the agent in it, its state, folder and title;
  `host_read host=mac:desk target=<pane>` reads one screen; `host_read host=mac:desk target=all` checks in on
  every agent at once (state plus the last 15 lines each, up to 12 agents). Reading counts as outside text,
  as for any host: it marks the chat tainted.
- **Drive.** `host_send host=mac:desk target=<pane> text=...` submits a prompt, `keys=[...]` answers a dialog
  or interrupts (`ctrl+c`). It is the same owner card as any `host_send`, in a live chat turn only, and a
  helper HQ spawned still cannot type into another session (`SPAWNED_REFUSAL`). Text to a pane blocked at a
  dialog is refused with its screen, as everywhere.
- **Hand back.** The shell was always the owner's: nothing is locked, they may type too. HQ's last input shows
  as `hq_input_secs_ago` in `desktop.look` (one hour), so either side can tell a terminal HQ has been in. HQ
  says when it stops. There is no start, stop, resume or remove on a terminal from here.
- **Lockdown** (`host_lockdown`, `hq host lockdown`) stops the typing; looking keeps working. The `:desk`
  views are not part of "every host" for lockdown: they are the same computer, which the lockdown already
  covers.
- A host older than this change answers `host_too_old` for `:desk`; `host_update` fixes it.

**One yes per terminal.** `desk_terminal` (`list`, `take`, `start`, `read`, `type`, `keys`, `release`) is the
other door to the same terminals: the owner approves a terminal once, and the agent then reads and types there
with no further card. `start` opens a new terminal for it, shown as a tab of the desktop app. What that means,
and how it ends, is in `docs/security/DESK_TERMINALS.md`.
