# Space awareness: agents in one repository that know about each other

Status: proposed (2026-12-11). Extends `docs/plans/agent-teams.md`, which covers one team; this
plan covers several independent teams working in the same repository.

## The problem

The owner opens three lead agents in one repository from the desktop app, for example
`~/work/example-app`. Each lead starts its own team of workers under it. Today:

- The leads cannot message each other. Each one is a separate team, and `session_message_send`
  only reaches a parent, a child, a session on the same task, or a member of the same team.
- An agent that is already working never hears that a new agent joined the folder. Only the
  newcomer is told, by the Claude Code `SessionStart` hook.
- What the leads' workers do is invisible to the other leads. Workers run in HQ worktrees, which
  are different folders, and presence matches by folder prefix.
- All of the above works only for Claude Code. Codex, Antigravity, Copilot, OpenCode and pi panes get
  nothing.
- Nothing says what an agent *is about to* change. The touch log records a file only after it was
  written, so a collision is noticed when it has already happened.

## What exists today

| Piece | Where | What it does | Limit |
|-------|-------|--------------|-------|
| Space notes | `hq-host/src/presence.rs`, written by `hq-desktop/src/terminals/presence_out.rs` | One JSON file per desktop space: panes, cwd, agent kind, state, title. Rewritten at least every 30 s. | Desktop panes only. No HQ-spawned workers. No join or leave events. |
| Touch log | `presence.rs` (`record_touch`, `touched_by_other`) | Which pane wrote which file in the last 10 minutes. | Filled by a Claude `PostToolUse` hook only. Keyed by space, so worktrees are missed. |
| `hq space` and `hq space hook` | `hq-cli/src/commands/space.rs` | Lists neighbours; three hooks (`session-start`, `pre-edit`, `post-edit`) give context. | Claude only, opt-in switch in `hq-desktop/src/awareness.rs` that edits `~/.claude/settings.json`. |
| Agent messaging | `hq-tools/src/a2a.rs` | Attested messages on a task thread, typed into the recipient when it is idle (`deliver_if_idle`). | Needs a `harness_sessions_registry` row on both sides and a shared task or team (`authorize_with`, `team_thread`, `same_team`). Desktop panes have no row: they get only `HQ_PANE` in their environment (`terminals/session.rs` `env_for`). |
| Team roster | `a2a.rs` `team_roster` | Every session in one tree. | One tree; nothing joins trees. |
| Per-session MCP | `hq-host/src/hooks.rs` `session_mcp_flags`, `session_mcp_env` | Gives a host-launched session its own HQ MCP endpoint and token. | Used for HQ-spawned sessions (`host/mod.rs`), not for desktop panes. |
| Agent detection | `hq-host/src/detect/manifests/*.toml` | Knows claude, codex, copilot, opencode, pi, antigravity, hermes and their states. | Already agent-agnostic: this is the seam to build on. |

## What other CLIs offer

Checked against each vendor's docs on 2026-12-11. Re-check before building an adapter, since these
change quickly.

| Agent | Hooks | Can a hook inject context |
|-------|-------|---------------------------|
| Claude Code | Yes (`SessionStart`, `PreToolUse`, `PostToolUse`, `UserPromptSubmit`) | Yes, `additionalContext` |
| Codex CLI | Yes, on by default (`SessionStart` and `PreToolUse` confirmed; others to check) | Yes, `additionalContext`, capped by `additionalContextLimit` |
| Antigravity CLI (replaced Gemini CLI) | Yes (`SessionStart`, `PreInvocation`, `PreToolUse`, `PostToolUse`) in `~/.gemini/config/hooks.json` | Yes, `injectSteps` system messages; `PreToolUse` cannot stay silent (see W7) |
| Copilot CLI | Not verified | Not verified |
| OpenCode | Plugin events (JS), not verified | Not verified |
| pi | Not verified | Not verified |

Every one of them speaks MCP, and every one runs in a host pane that HQ can type into when idle.

## Design

### 1. One scope: the repository, not the folder

Two agents are neighbours when their working folders resolve to the same `git rev-parse
--git-common-dir`. That puts a lead in the main checkout and its workers in HQ worktrees in one
scope. A folder that is not a git repository falls back to today's folder prefix match. The space
stays the unit the desktop shows; the repository key is added beside it.

### 2. Every agent gets an identity

A desktop pane that runs a detected agent gets a lightweight registry row (`origin: desktop`, the
pane name, cwd, repository key, agent kind), created when detection first sees the agent and
settled when the pane exits. That row is what a2a, the roster and delivery already key on, so the
existing attestation (the gateway sets the sender, the model never names it) carries over. Desktop
panes also get the session MCP endpoint through `session_mcp_env`, so an agent without hooks can
still pull.

### 3. A small event log per repository

`presence/<repo-key>.events.jsonl`, bounded like the touch log. The host writes only structured
facts it observed itself:

- `joined` and `left`: pane, agent kind, folder, branch. Found by diffing the pane set in
  `presence_out.rs`, which is already agent-agnostic.
- `touched`: pane, path, time. From hooks where they exist, and from a host-side `git status`
  diff per worktree every few seconds for agents without hooks.
- `intent`: pane, a list of paths or globs, and a short label the agent gave. See 5.
- `overlap`: two intents, or an intent and a touch, that share a path.
- `branch`: two agents on the same branch in the same folder, which is where most damage happens.

No event carries text a peer agent wrote except the intent label, which is capped at 80
characters, stripped of control characters, and always printed as quoted data.

### 4. Tiny notifications, one source, one adapter per agent

Each agent keeps a cursor into the event log. What it has not seen is folded into one line of at
most about 300 characters, newest first, with duplicates merged:

> HQ space: codex (pane t4) joined on branch main. claude t2 intends `src/auth/**` ("session
> refresh"). Run `hq space` for detail.

Delivery, in order of preference:

1. **Hook** where the agent supports context injection (Claude, Codex, Antigravity today): on session
   start, on every user prompt where the agent has such an event, and before an edit to a path another agent touched or claimed.
   This is the only push that reaches a working agent, and it costs nothing when there is nothing
   new.
2. **Idle typing** for agents without hooks, using the existing `deliver_if_idle` path. Only when
   the event matters to that agent (an overlap with its own claim or touches, or a direct
   message), never for a plain join, and never into a working or blocked pane.
3. **Pull** always: `hq space` and a `space_status` MCP tool return the full roster and recent
   events.

The awareness switch in `awareness.rs` grows into one switch per agent kind, each writing only its
own marked entries into that agent's config, with the same take-it-out-exactly rule.

### 5. Intents: say what you are about to change

`hq space claim <paths...> --label "..."` (and a `space_claim` MCP tool) records an intent that
expires after 30 minutes unless renewed. Leads are told in their session-start context to claim the
area they and their team are about to work in. A claim is advice, never a lock: nothing is
refused, but an overlapping claim produces an `overlap` event for both sides. `agent-teams.md`
proposes lease tools for sessions; claims should share that table rather than add a second one.

### 6. Leads can talk across teams

`authorize_with` gains one more relation: two running sessions with the same repository key may
message each other. The thread is a per-repository coordination task, created on first use, so
the record survives and the owner can read it. Rate limits, `MAX_MESSAGE_CHARS` and the
untrusted-content taint rules apply unchanged: a message from another agent is content, not an
instruction. Workers reach other teams through their lead, which keeps fan-out bounded.

`team_roster` gains a `scope: repo` mode that lists every tree in the repository: each lead, its
workers, their folders, branches and claims. That is how leads find work their teams could share.

## Known ceilings

- When two agents share one folder and one lacks hooks, the host-side `git status` diff sees that
  a file changed but cannot always say which agent changed it. Such touches are recorded as
  "unattributed" rather than guessed.
- Claims are only as good as the agents' willingness to make them. The session-start context asks
  for them; nothing enforces it.
- Idle typing adds a turn to the recipient's conversation. That is why it is reserved for overlaps
  and direct messages.
- Everything stays on the machine, except a2a messages, which follow the vault and task rules
  they already follow.

## Workstreams

| # | Slice | Proof |
|---|-------|-------|
| W1 | Repository key in presence; `find` and the touch log keyed by it; HQ worktree sessions listed in the space notes | Unit tests with a main checkout and two worktrees of one repository |
| W2 | Join and leave events from the pane-set diff, event log with cursors, the folded one-line notice | Unit tests on the diff and the fold; `hq space` shows recent events |
| W3 | Claude hook adapter drains unseen events on `UserPromptSubmit` and `SessionStart` | Desktop run: open a second agent, the first hears it on its next prompt |
| W4 | Desktop panes get registry rows and the session MCP endpoint | A desktop pane can call `space_status` and appears in `team_roster` |
| W5 | Cross-team messaging by repository key, coordination task, `team_roster scope: repo` | a2a tests: two unrelated trees in one repository can message, two in different repositories cannot |
| W6 | Claims and overlap events | Unit tests; overlapping claims notify both sides |
| W7 | Codex and Antigravity hook adapters in the awareness switch | Each adapter adds and removes exactly its entries; live check with each CLI |
| W8 | Host-side `git status` touches and idle-typed overlap notices for agents without hooks | Live check with a Copilot or pi pane |

W1 and W2 need nothing else. W3 needs W2. W5 needs W4. W7 needs W3. W8 needs W2 and W4.

### W7 research: Codex CLI and Antigravity CLI hooks

Verified on 2026-12-11 (`codex-cli 0.175.0` against its official docs; Antigravity CLI against its built-in guide and live runs).

**Codex CLI**
Docs: https://developers.openai.com/codex/hooks and https://github.com/openai/codex

- **Config file**: `$CODEX_HOME/hooks.json` (defaults to `~/.codex/hooks.json`). JSON object with a top-level `"hooks"` map of event names to matcher groups (`{ "matcher"?: string, "hooks": [{ "type": "command", "command": string, "timeout": number }] }`), with `timeout` in seconds (default 600 s; HQ uses 5 s). Inline `[hooks]` in `config.toml` is also supported; HQ uses standalone `hooks.json` so `config.toml` stays untouched.
- **Events**: `SessionStart` (matcher `startup|resume`), `UserPromptSubmit` (no matcher), `PreToolUse` (matcher `apply_patch|Edit|Write`), `PostToolUse` (matcher `apply_patch|Edit|Write`).
- **Stdin JSON**: `session_id`, `cwd`, `hook_event_name`, plus `tool_name`, `tool_use_id`, `tool_input` (and `tool_response` on `PostToolUse`). For `apply_patch`, the unified patch block (`*** Update File:`, `*** Add File:`, `*** Delete File:`, `*** Move to:`) arrives in `tool_input` (under `input`, `patch`, `command`, or as a plain string); `Edit`/`Write` style tools pass `tool_input.file_path`. A single `apply_patch` may name several files: `post-edit` records all of them and `pre-edit` warns on the first match.
- **Output**: `{ "hookSpecificOutput": { "hookEventName": "<Event>", "additionalContext": "<text>" } }`. Never exits 2 or emits `decision: "block"`.
- **Caveats**: `apply_patch` hook firing was added around v0.123.0; `PreToolUse` `additionalContext` support has had version-dependent caveats in older builds; unmanaged hooks may require review and trust via `/hooks`.

**Antigravity CLI (`agy`, 1.5.29), which replaced Gemini CLI**
Source: the hooks guide built into `agy` ("Lifecycle Hooks (`hooks.json`)"), checked against real runs of `agy -p` with a throwaway workspace hook.

- **Config file**: `~/.gemini/config/hooks.json` (global; `.agents/hooks.json` in a workspace). Top-level keys are hook names, each mapping events to handlers, so HQ owns exactly one key, `hq-space`, and turning off removes only that key. A hook the person named `hq-space` themselves is never replaced.
- **Events used**: `SessionStart` and `PreInvocation` (flat handler lists), `PostToolUse` (grouped, matcher `write_file|edit_file`, confirmed to skip the shell tool).
- **Stdin JSON** (camelCase): `conversationId`, `cwd`, `hookEventName`; tool events carry `toolCall {id, name, args}`, with the file in `args.Path` for both `write_file` and `edit_file`. `PreInvocation` adds `invocationNum` and fires before every model call, so a join that happens mid-turn reaches the agent on its next model call; the event cursor keeps it from repeating.
- **Output**: `SessionStart` and `PreInvocation` reply `{"injectSteps":[{"systemMessage":{"systemMessage":"<text>"}}]}`, which the model was seen to read. Output is parsed strictly, so with nothing to say the hook prints `{}`.
- **Left out**: `PreToolUse`. In a real run a `PreToolUse` hook that answered `{}` made agy deny the write, contrary to the guide's "fail open", and the only accepted answers (`allow`, `ask`, `deny`) each override the person's own permissions. Antigravity agents therefore get no pre-edit warning from a hook; they still record their edits, so every other agent is warned before touching the same file, and W8's idle notices can cover them.

## Not doing

- File locks or refusing an edit. Agents stay free to work; they are told, not stopped.
- Free-text broadcast to every agent in a repository. Peer text goes only through attested a2a
  messages to a named recipient.
- A new daemon or message bus. The event log is a file next to the space notes, as the touch log
  already is.
