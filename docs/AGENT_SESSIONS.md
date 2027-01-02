---
audience: build
order: 10
summary: "How HQ starts, watches and drives coding agent sessions."
updated: 2026-12-03
---

# Agent sessions

Agent HQ runs and monitors two kinds of agent in its built-in host (`hq host`, see
[AGENT_HOST.md](AGENT_HOST.md)): coding agents (Claude Code, Codex, Cursor, Pi, OpenCode,
Copilot CLI, Kimi, Qwen, Antigravity), which edit code, and general-purpose agents (Hermes,
OpenClaw), full assistants with their own tools and memory that never take code
work (see [General-purpose agents](#general-purpose-agents)). The host owns the terminals,
recognises which agent sits in a pane, and reports its state: `idle`, `working`, `blocked`
(waiting on a dialog or approval), or `done`. It replaced the earlier tmux-based runner,
which could only guess state from screen text.

A **host** is a machine running `hq host`. `native` (also written `local`) is the machine
HQ runs on. Any other host is a machine you paired (see [JOIN_A_MACHINE.md](JOIN_A_MACHINE.md))
and is reached over ssh, which is how HQ on a VPS can run and watch agents on a laptop
whenever the laptop is on and reachable over Tailscale.

### Choosing the agent (`agent_host.routing`)

`harness` is optional on `harness_session_spawn`. Left out, or `auto`, HQ picks the agent in plain
code, without a model: it walks the owner's list for the session's `purpose` and takes the first
agent that is known, allowed for that purpose (a general-purpose agent never takes `code`),
installed where it would run (checked on a local host; a remote host is trusted), under its
`agent_host.spawn_limits.max_live_per_harness` cap and below its quota block line (`docs/LANE_QUOTAS.md`).
When the first choice already runs `spread_after` sessions the next usable agent is preferred, so
a fan-out uses the fleet and not one lane. A reviewer that `observe`s sessions avoids those
sessions' agents when another is usable. The reply's `chosen` says which agent and why, and what
was passed over. The agents after it are its fallbacks if it cannot sign in or is rate limited.
Naming a `harness` skips all of this, so "use codex for this" is a per-task override.

**Allowance first.** Among agents that can take the work, the one with the most allowance left goes
first, read from the fresh live quota readings (`docs/LANE_QUOTAS.md`) in bands of 10 points, so two
agents at 82% and 88% keep your order while one at 85% beats one at 30%. An agent HQ has no fresh
reading for comes after those, and one on course to run out of its allowance comes last. The groups
above (not installed, over its cap, cannot report back, shares the meter of HQ's own brain, wrote the
work under review, crashes often) still come first.

**A review is routed by the code.** When the pipeline starts a review for a builder, HQ reads the
builder's diff on the computer that holds it (`git diff --numstat`, counts and paths only) and
tags it: `rust`, `ts`, `kotlin`, `python`, `sql`, `docs`, plus `security` when a governance, auth,
publish or sandbox path changed. Among agents with about the same allowance left, the review goes to
the one you listed for that stack (`agent_host.harness_profiles.<agent>.strengths`, empty unless you
write it) and then to the one whose past reviews of that stack earned the best record. The review
goes to a different agent than the builder when another can take it. The record is plain counts:
an approval whose pull request then passes CI is +1, one whose pull request fails CI is -1, and a
review that asked for changes before an approval that passed is +1 (`review_outcomes`). A lane's score
for a stack is smoothed, stays between -20 and +20, is 0 until it has three outcomes for that stack,
and forgets outcomes after 90 days, so no lane is ever shut out for good.

**Weight of the work, and what a lane is trusted with.** HQ gives each start a weight from things
it can count, with no model judging: a `weight` hint (`light`, `standard`, `heavy`) the caller named,
else the purpose and the brief. Watching, odd jobs and short research are light; a review of a small
diff is light and of a large or security diff is heavy; code is standard, heavy when the brief runs
past 3,000 characters or the session owns six paths or more. A short brief never makes code light on
its own, only the hint does. Each lane has a ceiling, the heaviest work it is trusted with
(`claude-code` and `codex` heavy, `pi`, `qwen` and `kimi` light, the rest standard), which
`agent_host.harness_profiles.<name>.weight` replaces. Standard work is ranked as above. Light work goes
to the lowest ceiling first, so the strong subscriptions are kept for work that needs them, and heavy
work puts a lane below its weight last. It only orders: a lane running out of allowance still stays
behind whatever fits, and nothing is refused. The reply's `chosen.reason` names the weight when it
moved the pick.

**A lane with a bad record gets another chance.** Routing judges a lane on its last 7 days (the
`helper_scorecard` view keeps 30). A lane over the crash or zero-diff line is demoted behind the
rest, and once it has had no work for 6 hours it gets one trial run on light or standard work, with
the reason in `chosen`, so a lane fixed since (an install, a model swap) can show it before it has
gone a month unused. Heavy work, a lane that cannot report back and a reviewer's own lane never take a
trial.

```yaml
agent_host:
  routing:
    code: [claude-code, codex, cursor]     # empty list: the built-in order
    research: [pi, antigravity, opencode]
    review: [codex, claude-code]
    general: [pi]                          # monitor and general
    spread_after: 3                        # 0 never spreads
```

While an order is the built-in one (you listed none for that purpose), an agent HQ cannot hand its
session tools to (a terminal Cursor, Antigravity or pi session cannot call `report_done` or message its
parent) is tried after one that can, so a helper HQ drives is not one that can never say it is done. A list
you wrote stands exactly as written.

The built-in orders are a starting guess (code starts with Claude Code, reading work with the
lighter lanes), not a ranking of what any vendor is good at: set your own. An agent session
delegating with `harness: "auto"` chooses the same way among its own agent and the ones in
`agent_host.teams.harnesses`; with none listed that is its own agent.

### Choosing the computer (`agent_host.placement`)

With more than one computer paired, a start that names no `host` is scored
(`harness_session/placement.rs`) against what each computer last said about itself
(`host.facts`, the machine registry; `hq machines list`). The tool tells the model to leave `host`
out unless the work needs one computer, so several starts spread across computers. First the hard
stops, each said in the reply's `placed.passed_over`: the machine is not set up as a helper host
(when the owner gave it roles that leave `helper_host` out), it did not answer its last look, the
agent the start needs is not usable on it, it lacks a program the start names in `needs` (such as
`cargo`), it has no sandbox program and the helper would start
sealed off, it cannot take the start's folder, its free disk is under `placement.min_free_gib`
(default 5 GB, doubled for heavy work), its memory is under critical pressure, or its battery is
under 20% and off a charger. Then a score over the rest: the owner's `placement.repo_hosts` pick and
the machine's `priority` (lower first), the default computer, headroom (disk, memory, load), power,
a metered link, heat and the helpers already running or being started there. A computer with less
than 10 GB free is chosen only when nothing roomier fits. Facts older than 30
minutes, or never taken, count for nothing: unknown is not a reason. A start that fits nowhere fails
with words `choose::is_lane_wait` recognises ("no computer can take"), so the pipeline's refill
queue retries it. Naming a `host` is obeyed, except that one known to lack a `needs` program is
refused with the computers that have it; a delegation stays on its lead's computer; a
start without its sandbox is not placed; with one computer, or no computer with a usable agent,
nothing changes. Off with `agent_host.placement.enabled: false`.

**A start in a folder** (`harness_session/placement_folder.rs`). Each computer is asked for the
folder as written, then for the same place under its own home (`/Users/<one>/Developer/app` is
`/Users/<other>/Developer/app` on another). The work moves off the computer that has the folder as written
only when the start asks for a `worktree`, and the other copy has the commit the work starts from
with no branch of the same name pointing elsewhere; the worktree is then pinned to that commit, and
the reply's `placed.folder` says where it went. Uncommitted and unpushed work is never left behind.
A caller held to a folder list is only moved where it may already start, so a move never makes a new
folder-approval card. A computer named in `repo_hosts` is taken without being asked.

### A helper that sits still, and one lost with its computer

- **Sitting still.** After `agent_host.stall_minutes` of an unchanged screen: a helper at a sign-in,
  usage or sandbox failure that changed nothing moves to the next lane (as at exit). One at its own
  prompt that never finished a turn is typed one fixed redirect and the clock starts again. Only if
  the screen then stays put does the chat (else your inbox) hear, with a line saying the redirect
  went. A helper in the middle of a command or at a dialog is told at once. Off with
  `agent_host.failover.on_stall: false`.
- **Lost with its computer.** A host that goes silent and answers again writes a `host_gap` event
  (a short silence) or `host_back` (one that raised the not-answering alert) on each helper that ran
  there. A helper found missing in the half hour after, that did nothing since, is resumed
  (`harness_session_resume`, so its task's checkpoint and branch lead it on) up to twice, with one
  plain line in the chat. Everything else keeps the exit handling. The resume notes are the task
  checkpoints written at each finished turn and at the exit, so a helper lost mid-turn goes on from
  the last of those. Not covered: a `wait_for_host` set by the chat still only reminds; it does not
  run the work.

### When a helper's connection drops (`harness_session::network_drop`)

A coding agent that cannot reach its API prints a transport error ("Unable to connect to API", a
stream that disconnected) and goes quiet or exits, which the host reads as a finished turn. Another
lane would fail the same way, so this is not a failover. HQ holds the helper instead: it is not
called finished, its task is not sent to review, the review pipeline and the chat are told nothing
(an exited helper's `exited` wake is not written), and the stall redirect leaves it alone.

- **Retries:** once HQ's probe (a TCP connection to the lane's own provider host, nothing sent) has
  worked without a break for 5 seconds, then 30 seconds, 2 minutes and 5 minutes, and that long
  since the last try, a live helper is told to carry on (a fixed line typed to it) and an exited one
  is resumed with that line. The first sweep that sees the link up starts the clock, so the first
  try comes about a minute after the link returns.
- **The cap:** six tries without the helper doing new work (`finished`, `commit`, `report_done`), or six
  hours. Then the task is blocked, the lead is told, and you get one item, "Helper ... lost its
  connection and was parked". HQ does nothing more until you `harness_session_resume` it.
- **What is read:** only the last rows of the screen, only phrases an agent CLI prints for its own
  API call failing, and for a live helper only an error printed after HQ's last retry line.
  A helper that already called `report_done` is never held.
- **Events:** `net_hold`, `net_retry`, `net_released`, `net_parked`. Known limit: the probe runs on the
  machine HQ runs on.

### When a lane fails before it starts (`agent_host.failover`)

A helper can stop at a sign-in that ran out, a usage or rate limit, or a sandbox that will not start
(the nested macOS sandbox a codex run dies in). If HQ can show it changed nothing, it does not ask
you which lane to use next: `harness_session::failover` stops the failed session (or reads its
exit), takes the clean worktree back, and starts the same brief on the next lane of the routing order
that is usable now and has not failed in this chain.

During a Drive turn, `harness_session_failover` is the one bounded exception to the rule against
starting sessions. It reads the driven session's live screen and moves only a detected sign-in,
quota or sandbox startup failure before any work. It keeps the task brief and the same clean
worktree. `harness_session_spawn` and `work_intake` remain refused during Drive.

- **Nothing changed** means no `finished` or `commit` event, no `report_done`, and the host's own look
  at the folder (`worktree.status` against the commit it started at) shows no changed file and no new
  commit. A host that cannot look is taken as work: HQ never guesses "nothing".
- **What carries over:** the task, goal and definition of done, the chat that watches it (and Drive,
  if it was on), the parent session, the branch (a clean worktree is made again on it), the
  `owns` paths and the command policy. The brief is what the helper was first told (`session_briefs`,
  kept for fresh starts only), else its task's text, else its goal.
- **What does not move:** a helper held to the strict sandbox, one with its sandbox lifted, a stack
  run, an agent you run by hand, and a start from text an outsider could have written. The owner is
  told as before, with a line saying why HQ did not move it.
- **Limits:** `max_moves` (2 by default, configurable) per piece of work, and a lane is never
  tried twice in a chain.
- **What you see:** one task comment, the events `failed_over` and `failed_over_from`, and one line in
  the chat. The line has no model turn behind it. Screen text is read for fixed phrases and kept in
  the event only; it is never copied into a chat message or a task comment.

Drive also heals itself for one cause. A guard that switched it off because the helper's task had
left `in_progress` switches it back on when the task is `in_progress` again
(`registry::restore_drives_after_task_resumed`, one pass per supervisor sweep). Drive you switched
off, the instruction budget, the key allowance and the no-progress stop stay off.

### Choosing the model

`harness_session_spawn`, `work_intake` and `hq sessions spawn --model <id>` take an
optional `model`, passed to the agent's CLI with its `--model` flag (Claude Code, Codex, Cursor,
Pi, OpenCode, Copilot CLI, Kimi, Qwen and Antigravity all take one). The id is the CLI's own,
for example `sonnet` or `haiku` for Claude Code. It is stored with the session, so a resume or a
host restart starts the agent on the same model, and the result reports it as `model` (null
means the agent's own default). An agent with no model flag HQ knows (Hermes, OpenClaw) refuses
a model instead of starting on its default, and so does an id that could read as a flag.

## What HQ can do

| Tool | Effect |
|------|--------|
| `harness_session_spawn` | Start an agent on a host. Returns a `session_id`. |
| `harness_session_send` | Submit a prompt, or press `keys` (`down`, `enter`, `esc`, `ctrl+c`) for a dialog HQ cannot read. Drive, an agent session, a claude.ai connection, an `hq_ask` reply and a turn that read untrusted content answer a dialog HQ can read with `harness_session_answer`, never with keys, and at one it cannot read may only press `esc` or `ctrl+c`. An automated caller may not press `esc` or `ctrl+c` to stop a turn the owner started (the daemon remembers who gave each session its latest prompt; after a restart nothing is refused). |
| `harness_session_pending` | The dialog a blocked session waits at, as data: its number (`seq`), kind, question, command or path, folder and options. |
| `harness_session_answer` | Answer that dialog by option (`seq` and `option`), or `decline` it, optionally with a `message` sent as the next prompt. |
| `harness_session_wait` | Block until the session goes `idle`, `done` or `blocked`. `session_ids` (up to 10) waits for several against one deadline and returns one report per session, each with its own turn result; one that cannot be reached reports its error and does not fail the rest. |
| `harness_session_events` | What happened to sessions, a task or a team, as compact events after a cursor, waiting up to 45 s for the next one. See "Following sessions by events". |
| `harness_session_logs` / `_status` / `_list` | Read output and live state. `logs` with `since` returns only what is new. |
| `harness_session_stop` / `_resume` | Close the workspace, or continue a stopped session. |
| `host_list` | Which hosts exist and whether each answers right now. |
| `host_agents` / `host_read` | Read-only view of every agent on a host, including ones you started by hand. |
| `host_send` | Prompt (`text`) or press `keys` in an existing pane by pane id or agent name, including one you started by hand. `host` is required. |

The `harness_session_*` tools only change sessions HQ launched. An agent you started yourself
is visible and readable, and `host_send` is the one way to steer it: it checks the target
first, sends nothing to an unreachable host or a stale pane id, and refuses text while the
agent is blocked at a dialog (it returns the screen so the dialog can be answered with
`keys`). `hq sessions list|spawn|status|logs|send|stop|resume`
mirrors the tools, and `hq sessions spawn <harness> --host laptop --cwd <path on laptop>`
starts one on a remote host. The folder is optional: with none, or with one the machine does
not have, the session starts in a folder inside that machine's own `Documents/HQ`, which the
host creates (a missing folder keeps its name there; no folder gives the agent a folder of its
own). The result says so in `cwd_note`. A folder that exists is used exactly as before, and a
home or root directory is still refused.

There is no terminal UI to attach to: read a session with `harness_session_logs` or the web
app, and list every agent on a machine with `hq host status`.

## Behavior worth knowing

- **Dialogs are not answered for you.** If an agent stops at a startup dialog, `spawn`
  returns the screen and types nothing. Claude Code's workspace-trust prompt defaults to
  "No, exit", so pressing Enter would quit it. Read the screen, then send `keys`. Only
  Antigravity, whose default is verified to be "trust", is accepted automatically.
- **Dialogs are data.** For Claude Code, Codex and Copilot, `harness_session_status`, `_list`
  and `_wait` say when a blocked session waits at a dialog HQ can read (`pending_seq`, its
  number, and `pending_kind`); `harness_session_pending` returns the dialog itself. The dialog's
  text is the agent's output, so reading it counts as reading untrusted content, the same as
  `harness_session_logs`. `harness_session_answer` names that
  number, so it never answers a dialog that replaced the one that was read: it is refused, and
  the caller reads again. HQ moves the agent's cursor and presses Enter only once the screen shows
  it on the chosen option. `registered: false` (`not_registered`) means the dialog was still open
  afterwards.
- **"Don't ask again" is the owner's call.** An option marked `remember` lets the agent do the
  same thing later without asking (Copilot's path dialog even highlights "remember this path").
  Drive, a session's own token, a claude.ai connection, an `hq_ask` reply and a turn that read
  untrusted content may pick only one-time answers or decline. Reading the dialog with
  `harness_session_pending` counts as reading untrusted content, so a model that has read it
  never widens an agent's permissions: the owner does that from the web Sessions panel, which
  shows one button per option. An option that opens a text field is never picked: decline with a
  `message` instead.
- **A yes that loses something is the owner's call too.** A command dialog whose command deletes,
  stops, drops or overwrites (`hq_core::losing::dialog_verb`), or one cut too short to judge, is
  refused to the same automatic answerers; they may still decline it. `harness_session_pending`
  and the inbox show such a dialog with `loses: true` and its `verb`. A session's command policy
  still applies its own rules, which the owner chose.
- **Following output without rereading it.** `harness_session_logs` with `since: ""` starts a
  cursor; each reply's `next` is the `since` for the next call, and the reply holds only the
  lines that scrolled off the screen since then, plus the screen now. An agent that redraws a
  full-screen view in place (Copilot) scrolls nothing off, so for it only the screen changes.
- **A blocked agent alerts once.** The supervisor (every minute) raises an action-needed
  item when a session blocks, and again only if it blocks in a new state.
- **A session a chat drives asks HQ first.** When the chat has Drive on, the block wakes the
  chat and nothing goes to the owner's inbox: HQ answers the prompt, or asks the owner for
  approval in its own name. If the prompt is still there after
  `agent_host.driver_grace_minutes` (default 5, 0 tells the owner at once), or the chat let go
  of the session, the owner gets the item after all. A chat that only watches tells the owner
  at once.
- **An answered prompt leaves the inbox.** When a session is no longer blocked, or ends, its
  waiting "needs an answer" items are retired, however the prompt was cleared.
- **A finished agent alerts once.** When the host reports `done` (the agent finished a turn and
  is waiting), the supervisor posts the last screen to the relay, so the operator hears about
  completion without the session having to exit. `idle` (nothing new happened) does not alert.
- **An unreachable host is not an exit.** If the laptop sleeps or leaves the tailnet, its
  sessions stay `running` and are left alone. They resume being watched when it answers.
  `harness_session_stop` fails for such a session rather than pretending to stop it.
- **A host that stops answering is reported.** Once a host with running sessions has been
  silent for `agent_host.unreachable_alert_minutes` (default 5, 0 turns it off), the supervisor
  raises one action-needed item naming the host and its sessions, which reaches the phone and
  web push like any other. When the host answers again the item leaves the inbox and a notice
  says it is back, with how long it was gone. A short silence says nothing. The outage is kept
  in the database (`host_outages`), so a daemon restart neither repeats the alert nor forgets
  it, and `hq doctor` lists hosts that are silent right now.
- **Where to run a long team.** A machine that sleeps stops every agent on it. Run long
  unattended teams on a host that is always on (a desktop or a server), and backend work on the
  server's own host where its toolchain allows. On a laptop, `agent_host.keep_awake:
  while_sessions` in that machine's config keeps it awake while an agent runs (see
  [AGENT_HOST.md](AGENT_HOST.md)); a laptop with its lid closed on battery still sleeps.
- **Prompts are confirmed, not just sent.** `agent prompt` writes the text and Enter
  together, but a TUI that is not listening yet can swallow the Enter and leave the text in
  its input box. `harness_session_send` and the initial prompt wait for the agent to start
  working. If it never does and the pane printed nothing after the echo of the typed text, HQ
  presses Enter once more and says so in the result. If the pane did print something (an agent
  HQ has no state rules for, such as Copilot CLI, never reports working), HQ leaves it alone and
  reports the prompt as stalled, because Copilot sends the last prompt again on an empty Enter.
  Read the output before resending anything by hand.
- **Copilot gets its first prompt at start.** Copilot CLI draws its screen, then reloads its
  MCP servers and clears whatever was typed meanwhile, so a fresh `github-copilot` session is
  started with `copilot --interactive=<prompt>` instead of having the prompt typed. A resume
  still types its prompt.
- Exit summaries use the last screen the supervisor captured while the agent was alive.

## A team run from outside

A remote client (a claude.ai connection, a web chat, the owner's own key) that starts a lead,
a builder and a reviewer used to get three unrelated sessions. `team: <root session id>` on
`harness_session_spawn` and `work_intake` starts the new session under that root
instead, with everything a delegated worker gets:

- the team's roster (`team_roster`);
- messages between members (`session_message_send`);
- stop-with-root;
- the limits in `agent_host.teams`: depth, children per session, running sessions per team
  and starts per hour.

Two rules apply to `team`:

- The root must be running and must be the team's root; naming a worker is refused with the
  root's id.
- A claude.ai connection may name only a team it started. An agent inside a session adds
  workers with `agent_delegate`, and the handoff key cannot reach a team.

A reviewer joining a team with a `task_id` and no `observe` observes the team's running
coding sessions, so their finished turns and commits reach it. Its command policy may not be
wider than the root's.

**Moving on to the next step.** File each plan step as a sub-task, and move a running session
on with `harness_session_link` to the next one:

- Its goal moves with it: the new task's title and description, with its acceptance criteria
  as the definition of done. Drive reads that, not the launch brief.
- The reply's `next_message` is the one line the session needs: "Continue with <task id>:
  <title>. Its acceptance is on the task." `continue: true` sends it.
- The task's description is never pasted into the session.

**Decisions a task waits on.** `task_decisions`, and "Waiting for you" on the task's page in
the web app, list every dialog the task's sessions and their teams wait on the owner for. Each
comes with its question, command or path, and options, for example a command a policy left to
you or a question an agent asked. Allow once and Decline there answer through the same route
as the phone's notification buttons, so a dialog that moved on is refused and the answer is
recorded with who gave it. The phone's Helpers screen does the same: `GET /api/harness-sessions`
carries each running session's open dialog as `decision` (`item_id`, `seq`, `options`,
`question`), and every screen that answers uses that alert when there is one. Only a helper
with no alert, such as one on an older server, is answered by reading its terminal and sending keys.

## Following sessions by events

A remote client that drives a team used to read every agent's screen to learn whether
anything changed: about 1.5k tokens a read, a hundred and fifty reads a run. The supervisor
now writes what happens to an event log, and `harness_session_events` reads it as one stream.

- **Kinds:**
  - `blocked`: with the dialog when HQ can read it (its number, kind, question, command and
    options, the text capped at 300 characters).
  - `question`: the agent asks the owner something.
  - `unblocked`: with how long it waited.
  - `finished` and `exited`.
  - `commit`: sha, subject and branch (see "Agents that share a repository").
  - `policy_decision` and `escalation`: what a command policy decided, and what it left to
    the owner and why.
  - `host_unreachable` and `host_back`: on each session of a host that stopped answering.
  - `policy`, `goal` and `drive`: written when a session starts or changes.
- **Scope:** `session_ids`, a `task_id` (the sessions working on it and their teams), or a
  `team` (a root session id). None reads every session the caller may see.
- **Cursor:** each reply has `next`. Pass it as `after` and the reply holds only what came
  since, oldest first, at most `limit` (50 by default) with `more` when there is more. Without
  `after` the reply holds the newest events and a cursor.
- **Waiting:** `wait_secs` (at most 45, under an MCP client's 60 second limit) holds the call
  until the first new event, so a client loops on one call instead of polling screens. Every
  waiting call shares one feed that checks for a new event about once a second, so many
  watchers cost no more than one, and nothing polls while nobody waits.
- **Who sees what:** the owner sees every session, a claude.ai connection the teams it
  started, and an agent with its own session token its own team. Naming a session outside
  that is refused.
- **Untrusted:** dialog text is the agent's own output, so reading events counts as reading
  untrusted content, the same as `harness_session_logs`.

**The numbers.** `harness_session_stats` (or `hq sessions stats [<root session id>] [--task
<id>]`) reads the same log into counts and times: dialogs and who answered them, how long
they waited (median, 90th percentile, longest, total), the command policy's allows, denies and
escalations, host outages, and finished turns, commits and exits. It quotes no dialog text.

**From a cloud client, read-only (opt-in).** A client somewhere else (a cloud session, a CI
job) can follow a team without any key that could change it. Set `AGENTHQ_SPARK_API_KEY` on
the server (unset, `/mcp` refuses it), give the client that key and HQ's `/mcp` URL, and have
it loop on one call:

```json
{"tool": "harness_session_events", "args": {"team": "<root session id>", "after": 0, "wait_secs": 40}}
```

sent through `hq_call` with `Authorization: Bearer <spark key>`. Each reply's `next` is the
next call's `after`. The Spark scope reads sessions, logs and events and nothing else: it
cannot answer, send, start or stop a session. Answering stays with the owner's phone, the web
app, or a full key.

### Reacting without polling, per client

Each kind of agent hears about other sessions in the way it can take it:

| Client | How it hears | Limits |
|---|---|---|
| An agent HQ runs (Claude Code, Copilot, agy, pi, Codex and the rest) | `harness_session_subscribe` (or `observe` at spawn): a message typed in at its next idle | Needs a task; at most 10 sessions; chains stop after three rounds |
| Claude Code in a terminal, outside HQ | `hq sessions channel` as a channel: an idle session wakes on each event | Claude Code's channels are a research preview, terminal only |
| Claude Code's Monitor tool, Codex, scripts, any background shell | `hq sessions watch`: one JSON line per event | A Monitor watch lasts at most 30 minutes: use `--until` and start it again |
| Claude Desktop and other MCP chats | Loop on `harness_session_events` with `wait_secs` | One model turn per wait; no way to push into the chat |

`hq sessions watch` follows this machine's HQ, or a paired one with `--remote <name>` (the
`remote_mcp` name, such as the hub a bridge pairing added). It starts from now (or `--after
<event id>`), prints only `--kinds` when given, and exits after the first event in `--until`:

```
hq sessions watch --remote server --session hs-pi-1a2b3c --until finished --until blocked
hq sessions watch --task FR-053 --kinds blocked --kinds exited
```

`hq sessions channel` takes the same flags and is a stdio MCP server that declares
`claude/channel`. Each event reaches Claude as `<channel source="hq-sessions"
session_id="..." kind="...">` with only the session id, the kind and the event id, never text
an agent wrote; Claude reads the rest with `harness_session_events` or `harness_session_logs`.
While channels are in preview, Claude Code loads a server it did not ship only with the
development flag, and only from an MCP config file (a project `.mcp.json` or user settings),
not from `--mcp-config`:

```json
{"mcpServers": {"hq-sessions": {"type": "stdio", "command": "hq",
  "args": ["sessions", "channel", "--remote", "server", "--task", "FR-053"]}}}
```

```
claude --dangerously-load-development-channels server:hq-sessions
```

## Command policies

A coding agent that asks before every command waits on whoever is there to answer, and one
that asks nothing can push, wipe a tree or print its environment. A **command policy** sits
between: commands it allows go ahead, commands it denies are refused, and only the rest reach
the owner. Policy is code. A model never approves a command.

```yaml
agent_host:
  command_policies:
    builder:                    # replaces the built-in builder
      allow: ["git status", "git add", "git commit", "cargo test", "pnpm codegen"]
      deny: ["git push", "git stash", "git reset --hard", "rm -r", "env", "pnpm deploy"]
      otherwise: escalate       # escalate | allow | deny
      scripts: escalate         # escalate | allow
    careful:
      extends: builder
      in_folder: ["mkdir"]       # commands allowed only on paths inside the session's folder
      allow_remove: ["cargo test"]
      deny: ["cargo publish"]
```

- **Which one.** `harness_session_spawn`, `work_intake`, `agent_delegate` and
  `hq sessions spawn --policy` take `policy`. Without one, a coding session gets `builder` and a
  review gets `reviewer`; monitors, researchers and general-purpose agents get none, and
  `policy: none` asks for none (every dialog goes to the owner, as before). The built-ins are
  generic: `builder` allows reading the tree, local git (including `merge`, `cherry-pick` and
  `pull`), build, test and doc commands for cargo, bun, pnpm, yarn and npm (`cargo nextest`,
  `bun run build`), read-only `gh pr`, `run` and `issue` looks, `cd` and a few output-only shell
  words, and allows `mkdir`, `touch`, `cp` and `mv` only when every path they name is inside the
  session's folder (an `in_folder` list, judged like a file edit there). It leaves to the owner
  anything that installs code (`npm install`, `cargo install`), talks to another machine, runs
  inline code, rewrites history (`git rebase`, `git checkout .`) or writes to GitHub. It denies `git push`, `git stash`, `git reset --hard`, `git clean`, `git checkout --`,
  `git restore`, `rm -r`, `env` and `printenv`; `reviewer` extends it and may also
  `git checkout --detach` and `git push`, never with `--force`, `-f`, `--force-with-lease`,
  `--mirror` or `--delete`. `reader` extends `builder` for helpers that read and check: it drops the git verbs that record or move work (`add`, `commit`, `branch`, `switch`, `merge`, `cherry-pick`, `pull`) and refuses every file edit. It is no wider than `builder`, so a lead on the default policy may start one; `reviewer` is wider (it may push) and a builder lead may not. The read-only roles (explorer, planner, reviewer, verifier) use it. `cloud-plan` extends `builder` for infrastructure work: it also allows
  `terraform` fmt, validate, init, plan, version, providers and `state list`; `az` account, group and
  resource reads; `gh pr`, `run` and `issue` reads; and `kubectl` reads of pods, deployments, services,
  nodes, namespaces and events, plus `logs`. It denies `terraform apply`, `destroy`, `import`, state
  changes and `output -raw`/`-json`, `az login`, token and key-vault secret dumps, `gh pr merge`,
  `gh workflow run`, `gh auth token`, `kubectl apply`/`delete` and `kubectl get secret`. A writing verb it
  does not list (`az group create`, `gh api`, a repository script such as `auto-import.sh`) goes to the
  owner as a dialog, as before; `terraform show` and `terraform output` print state values and are not
  listed. Ask for it with `policy: cloud-plan`. An entry of the same name in your config replaces a built-in.
  HQ's own session tools are answered under every policy, `none` included: `hq_discover`, and `hq_call` of
  `report_done`, `report_blocked`, `report_review`, the task, message, roster and scoped context tools
  (`policy::Trait::OwnToolNoAsk`, a subset of the session server's own list). `harness_session_publish`,
  `harness_session_request_merge` and `agent_delegate` still ask, and so does a gateway call whose inner tool
  the agent does not show, or one named for another server.
  A session started by another session may run only under a policy no wider than its
  starter's. The policy is resolved and stored with the session at launch (a `policy` event),
  so editing the config later changes new sessions, not running ones; a resume keeps it.
- **Matching.** A command line is split at `&&`, `||`, `;`, `|` and `&`, and is allowed only
  when every command in it is; a deny anywhere wins. A pattern names a command's leading words
  (`git push`) and flags that may appear anywhere after them (`git push --force` also catches
  `git push origin main --force`; `rm -r` also catches `rm -rf`). Git's own options before the
  subcommand (`git -C dir push`) do not hide it, and wrappers (`env X=1`, `nohup`, `timeout`,
  `sudo`) are looked through; `sudo` always goes to the owner. Command substitution, `eval`, a
  heredoc and inline interpreter code (`sh -c`, `python3 -c`, `node -e`) go to the owner unless
  the policy sets `scripts: allow`. Edits and paths inside the session's folder or worktree are
  allowed; anything outside goes to the owner. Relative paths in path dialogs resolve against the directory
  the shell command cd'd into when that directory is inside the session's folder, else against the session folder.
- **At launch.** Copilot starts with every tool allowed (`--allow-all-tools`) and the policy's
  denies as `--deny-tool=shell(...)`. Its rules name a command and subcommand but no flags, so a
  deny with a flag becomes the whole command (`git reset --hard` denies `git reset`), unless the
  policy allows that command (the reviewer's `git push`), when it is left to the dialogs. Claude
  Code keeps its permission bypass and gets a `PreToolUse` hook on its shell tool that refuses
  what the policy denies (see [AGENT_HOST.md](AGENT_HOST.md)). For both, `otherwise` and
  escalations apply only to the dialogs they still show: they do not ask before other commands.
- **In the supervisor.** When a session with a policy blocks at a command, edit or path dialog
  HQ can read, the policy decides. Allowed: HQ picks the one-time yes (never a "remember"
  option). Denied: HQ declines and tells the agent which rule. Anything else becomes the usual
  "waiting for you" alert, with a line saying why the policy left it to you. An answer that
  does not take raises the alert after all. Questions and trust dialogs always go to the owner.
  Each decision is a `policy_decision` event (command, decision, rule, outcome), and the task gets
  one summary line when the session finishes a turn or exits: how many commands the policy
  allowed, declined (by rule) and left to you since the last one.
- **Drive** does not answer a command dialog of a session with a policy: the policy decided
  it, and what it left open is the owner's. A remote client may still answer an escalation.

### When the owner wants a denied command anyway (`command_request`)

A deny guards against a slip; it is not a wall the owner cannot lift. A helper whose policy
declined a command it truly needs calls `command_request` (`command`, `reason`). HQ checks that
the policy really denies that exact line (an allowed one needs no request, one the policy only
leaves to the owner just runs and asks in its dialog), files one inbox approval that names the
helper, the policy, the rule and the line word for word (and says when the command can lose work),
and returns `waiting_for_owner`. The owner's answer carries itself out: the card's filing is
recorded (`command_requested`), and the session supervisor's sweep (`command_request::
apply_owner_answers`) finishes it, with no call from the helper (who may have ended its turn).
On a yes the approval is spent, the line is added to the session's stored policy (`Policy::approved`, whole lines only,
whitespace collapsed, at most 20, an event `policy_exception` and a task comment record it) and the
session restarts once with a note, because Claude Code's hook and Copilot's launch denies cannot
change on a live process. `git push origin main` approved does not approve `git push origin main
--force` or a longer line holding it. Whoever asked (a worker's parent, or the session itself on a
decline) is told the answer in a note; the restart note reaches the session. A helper that calls
again first spends the approval itself and the sweep finds nothing left to do. A decline is final
for that line. The approval belongs to one
session: a worker it starts resolves its own policy afresh and never inherits it.

**A worker asks its parent first.** A session another session delegated does not file the card
itself: HQ tells the parent (the same message a finish or a block sends), and the parent decides
whether the owner needs to be asked. If it does, it calls `command_request` with `for_session` set
to the worker (only a session it started, at any depth); the card then says which session asked.
Only the owner's yes counts, whoever filed the card. A root session, started from the owner's chat
or by hand, files the card directly.

### What actually stops each deny

A deny guards against a slip. What stops the action for certain is the agent not having what
it needs to do it:

| Deny | What stops it for certain |
|------|---------------------------|
| `git push` | The builder holds no git credential: the sandbox hides the credential stores (`agent_host.sandbox.hide_credentials`, on by default) and HQ passes no token. Give push rights only to a reviewer's profile, through a harness profile's `env`. |
| A deploy, a migration on a shared database | The deploy key lives only in the owner's or the reviewer's environment (a harness profile's `env`), never the builder's. |
| `git stash`, `git reset --hard`, `git clean`, `git checkout --`, `git restore` | A worktree per writer (see below): another agent's changes are not in the tree these act on. |
| `rm -r` | A worktree, and commits: what was committed comes back from git. |
| `env`, `printenv` | The sandbox's allowlisted environment: HQ's own tokens and other agents' environments are not in it. |

## Agents that share a repository

Two agents editing one working tree overwrite each other, and one running `git stash` or
`git checkout` takes the other's changes with it. HQ keeps writers apart:

- **A worktree of its own.** `harness_session_spawn`, `work_intake`, `hq sessions
  spawn --branch <name>` and the web's New agent dialog ("Its own branch") take `worktree`:
  - `{"branch": "<name>"}` for a writer. The host makes a git worktree of the folder's
    repository at `<HQ folder>/worktrees/<repository>/<session>`, on that branch (made from the
    folder's current commit if it does not exist), and the agent starts there. A branch
    checked out in another worktree is refused, so a branch has one writer.
  - `{"branch": "<name>", "from": "<ref>"}` makes a new branch at that ref instead of the
    folder's current commit (`hq sessions spawn --branch <name> --from <ref>`). `from` is
    ignored when the branch exists, and it is refused with `detached`, which is already at its
    commit. Use it to start a worker at its lead's branch.
  - `{"detached": "<commit or ref>"}` for a reviewer, which gets that commit checked out
    detached.
  - The worktree counts as approved because it comes from a folder that already is. The reply
    has `worktree` (`path`, `repo`, `branch` or `detached`, `head`, and `from`, `copied` and
    `not_copied` when they apply).
  - **Files git ignores.** A new worktree has none of the repository's untracked, ignored files
    (`.env`, `node_modules`). A `.worktreeinclude` file at the repository root names the ones to
    bring along, in gitignore syntax:

    ```
    .env
    .env.local
    node_modules/
    target/
    ```

    Only paths the file names and git ignores are copied, up to 500 paths, from the folder the
    session was started in. They are copy-on-write clones on APFS, btrfs and XFS, and plain
    copies elsewhere. The worktree's own `.worktreeinclude` (the one at the commit it starts
    from) is read first, then the folder's, which may be untracked. A repository with neither
    falls back to `default.worktreeinclude` in the host's HQ folder (`~/Documents/HQ`), when the
    owner wrote one: a single `node_modules/` line there warms every JS and TS repository without
    a file per repository. A path the worktree already
    has is left alone. Copying happens when the worktree is created, not on a retry or a resume
    that finds it again. What was copied is in `worktree.copied`; paths that could not
    be are in `worktree.not_copied`, and a failure never fails the launch.
  - **A port per session.** Every session's environment has `HQ_PORT`, a number from 20000 to
    29999 worked out from the session id, so two agents' dev servers do not collide. A restart
    gets the same one.
  - **Where it stands.** `harness_session_status` reports `worktree_status` (`changed` files,
    `ahead` and `behind` the commit the session started at, `branch`, `head`) for a session with a
    worktree still in place. If the host cannot say, the reply has `worktree_status_error`
    instead. `harness_session_list` does the same for running sessions when passed
    `worktree_status: true`, with one host call per session; without it the list makes none.
  - `agent_delegate` takes `worktree: true` for a branch named for the worker's sub-task
    (`hq/<task id>`), or the same object.
- **Or paths it owns.** Without a worktree, a coding session (`purpose: code`) in a folder
  another running coding session writes in is refused unless both name `owns` paths (relative
  to the folder) that do not overlap. No `owns` means the whole folder. Not counted: a
  reviewer, monitor or researcher, the new session's own parent (it delegated the work and
  waits on it), and a session the host no longer has.
- **A reviewer sees commits, not a moving tree.** When a writer finishes a turn, the
  supervisor reads the commit its folder is at. A new one is named in the finished alert, in
  the message to whoever delegated it and to the sessions observing it ("committed <sha>
  \"subject\" on branch <b>"), and recorded as a `commit` event. A reviewer then checks out
  that sha detached in its own worktree, so it reviews exactly what was committed.
- **Cleanup.** At `harness_session_stop`, or when the agent exits, a worktree with nothing
  uncommitted is removed; one with changes is kept and the reply or the exit message says
  where. So is one where the helper wrote files git ignores (an `exports/` folder, a log), which
  are named; what a build or an install makes again (`target/`, `node_modules/`, `dist/`) does
  not count, and a reviewer's detached checkout always goes. The branch keeps every commit
  either way. `harness_session_resume` makes the
  worktree again on its branch, or finds it where it was kept.

## Sessions that work on a task

`harness_session_spawn` takes an optional `task_id` (an id or a display id such as
`FR-053`). The task is then the durable record of the work, stored in the session's
`mission_id`, and `harness_session_list` with `task_id` shows every session launched for
it. The task must exist and not be complete, and that is checked before anything is
launched. `harness_session_link` attaches a session that was started without `task_id`;
linking a running session counts as a launch in the table below, and linking one that
already ended only records the link. Each event leaves a comment on the task, and the web Tasks view picks it up at
once. Comments never quote the agent's screen: pane text is untrusted input, and task
comments are read back as trusted, so they point at `harness_session_logs` instead.
Status moves only from the states listed here, and the supervisor never sets `complete`: the
agent saying it is done is not verification. With `tasks.verification` off, the owner decides.
With it enforced, HQ's verifier completes a task only from evidence the session could not write
(a merged pull request with green required checks, a note's content hash, a probed URL) and
sends it back to the agent with the findings when that evidence is missing or says otherwise
(`docs/TASK_VERIFICATION.md`).

| Event | Task status | Notification |
|-------|-------------|--------------|
| Launched or resumed | `to_do`, `blocked` or `ready_for_review` becomes `in_progress` | none; the reply to the launch says it |
| New instruction sent | same as launch; commented only when the status moved | none |
| Working or idle, every sweep | unchanged, no comment | none |
| Blocked on a dialog | unchanged, comment | action-needed item, sent by the next value-bus run (every 5 minutes) |
| Finished a turn (`done`) | `in_progress` becomes `ready_for_review` | relay message, batched with other updates |
| Exited while no other session of the task is running | `in_progress` becomes `blocked` | relay message sent as an interrupt |
| Exited while another session of the task still runs | unchanged | relay message, batched |
| Stopped while nothing else holds the task | `in_progress` becomes `blocked` (a follow-up on work already up for review goes back to `ready_for_review`) | none |
| Stopped while another session holds the task, or closed by HQ after it finished | unchanged | none |

Each event is recorded right after the registry claim that makes it happen once
(`claim_state_alert`, or the running-to-exited update), and before the exit summary, so
the recorded event survives a daemon restart or a sweep cut off at its timeout. It is
recorded only once.

Offline behavior:

- **Laptop asleep or off the tailnet.** No event is produced and the task does not move. A
  session on that host still counts as running, so another session's exit does not block
  the task. When the host answers again, whatever happened meanwhile is reported on the
  next sweep. A `done` that was followed by an exit while the host was away shows up as
  the exit.
- **Daemon down.** Nothing is watched. On start the supervisor sweeps within a minute and
  reports anything that changed, once.
- **No chat to push to.** Interrupts and value-bus items wait in the relay's pending queue
  until a chat is known. Batched updates are dropped, but the task comments still hold
  them.

A session whose `mission_id` matches no task is treated as having none. Rows written by the
retired mission engine are like that.

## The finish record (what a session leaves on its task)

When a session on a task finishes a turn, reports done, exits or is stopped, HQ writes a checkpoint
and typed links on the task from facts it read itself (`crates/hq-tools/src/harness_session/finish_record.rs`).
There is no new table: it is an ordinary checkpoint under the actor `hq-finish-record`, plus links.

- **Git.** For an ACP helper, the host's turn record (`hq_host::TurnChanges`: files, line counts, commits,
  what the helper claimed but git does not show). For any helper with a worktree or tracked folder, the
  commit it made (never the commit it started at): a `commit` link with the branch as its label, and a
  `pr` link when `harness_session_publish` opened one. The commit subject is the helper's text and is
  quoted and labelled.
- **Files the acceptance names.** A helper with no HQ session tools (Cursor, Antigravity and pi in a
  terminal) cannot say what it left behind. HQ reads the paths the task's acceptance names and asks
  the host (`agent.files`) whether each exists in the helper's folder, with its size and SHA-256. The
  host never looks outside that folder. A host that is older or does not answer is reported as "could
  not look", not guessed.
- **`report_done`.** If the helper called it, its summary and output paths are included, quoted and
  marked "The helper said ... not checked by HQ". With it goes how the helper says it tried its change,
  or that it did not (see "HQ tries what it changes" in `E2E.md`).
- **Never the screen.** Pane text is untrusted and a checkpoint is read back as notes.
- **Nothing buried.** The newest checkpoint someone else wrote (a lease holder, the verifier) is carried
  into the record's summary, next step and open questions, so being the latest never hides what they asked for.

A reviewer or monitor writes nothing, a complete or archived task is left alone, and a record identical
to the latest one is not written twice.

**First prompt of a handoff or resume on an existing task.** The newest checkpoint and the commit and pull
request links are added after the prompt, headed as notes from earlier sessions (data, not instructions).

**Why the old "from git" sentence was missing on a terminal helper.** `mission::turn_note_owning` is built
from the ACP turn facts only. A helper in a terminal profile has no ACP facts, so its finished-turn
comment never had the sentence. The finish record carries what HQ can read for it (commit, files).

**Reports to a lead.** `report_to_parent` quotes the helper's stored `report_done` summary when there is
one; otherwise it quotes the screen and says so ("It made no report_done, so this is its screen, not a report").

## Handing work over from outside (`work_intake`)

A client that is not a web chat (an MCP client such as another agent) can start tracked work
in one call. `work_intake` takes `title`, `description`, `acceptance` (alias
`done_criteria`), `harness`, `cwd`, optional `host` (default local), `external_id`, `task_id`,
`prompt`, `space_id`, `initiative` and `drive`. It then:

1. Files an HQ task (acceptance criteria are appended to its description), or reuses the one
   `external_id` already names in that space, or works on `task_id`. The two are alternatives.
2. Starts one session linked to the task, with the task as its goal and `acceptance` as its
   definition of done. With no `prompt`, the agent is told the task title, description and
   acceptance.
3. Makes the one main chat the session's owner (`owner_thread`), so ready-for-review,
   blocked and exited notices post where the owner already looks (there is no chat list to find a
   new chat in) and HQ drives it from the start.

The result carries the task id and display id, session id, thread id and
`links.chat` (`/chat?thread=<id>`) and `links.task` (`/tasks?task=<id>`), and `handoff` says
what happened: `started`, `blocked_at_dialog` (the agent stopped at a dialog, so the prompt
was not typed and nothing is running yet; answer with `harness_session_send` keys) or
`existing_session`.

It is idempotent. The same `external_id` returns the same task (`task.deduplicated: true`),
and a task that already has a session its host still reports as running gets no second one.
A session marked running that its host no longer lists is stale and does not block a new one.
A host that cannot be reached when the task already has a running session is reported as
unknown, and no second session starts. If the launch fails (host unreachable, binary missing,
agent never started) the call errors, the unused thread is archived, no session row is written,
and the task stays so a retry reuses it. If the agent stops at a startup dialog instead, the
session stays registered and the task is set to `blocked` with a comment saying so (the comment
does not quote the pane, which is untrusted); the next instruction sent to the session moves it
back to `in_progress`.

Handoffs of different tasks start side by side. Starts of one task take turns, in one `hq`
process or several sharing the database: a second call waits for the first and then reports its
session. The turn is a row in `start_claims`, renewed while the start runs, and no database
transaction is held while a computer is asked anything.

A start can be cut off between the computer starting the agent and HQ recording it (the link
drops, or the `hq` process dies). HQ chose the session id beforehand, so the next call for that
task asks that computer first. An unrecorded agent found there is closed and a fresh one starts.
A computer that cannot be reached gets the call refused, with nothing started anywhere, until it
answers. A computer removed from HQ is no longer asked.

Two coding sessions started at the same moment in one folder are checked one after the other, so
the second is refused just as if the first had been running for a while. The caps on sessions
started over MCP or by `hq_ask` count starts that are still under way.

### Launch bounds, preflight and disconnects

A harness that cannot start used to leave the call waiting past an MCP client's roughly 60
second transport limit, with an orphan pane behind it. Now:

- **Preflight (local hosts, conservative).** Before anything is launched, HQ looks for the
  harness binary (`claude`, `agy`, `cursor-agent`, ... or the first word of a profile's
  `command`). It only does so when that word is a plain program name or an absolute path with no
  spaces, and the command has no `=`, `$`, `~`, quote, `&`, `;`, `|`, `<`, `>`, backtick or
  parenthesis. An env prefix (`CLAUDE_CONFIG_DIR=x claude`), `cd x && claude`, a quoted path or a
  `$VAR` is left to the shell and never blocks a launch. Search roots: the profile's `PATH`
  entries (literal `$PATH` and `~` entries skipped), then HQ's own `PATH` (never replaced), then
  `~/.local/bin`, `~/.bun/bin`, `~/.cargo/bin`, `~/.npm-global/bin`, `~/.volta/bin`,
  `~/.local/share/mise/shims`, `~/.asdf/shims`, `~/.local/share/pnpm`, `~/.claude/local`,
  `~/.nvm/versions/node/*/bin`, `/usr/local/bin` and `/opt/homebrew/bin`. A miss fails at once
  with `harness 'claude-code' is not installed on host 'local' (binary 'claude' not found on
  PATH; searched ...)`, listing the roots. Remote hosts are not preflighted: the gate does not
  expose their filesystem.
- **Bounded start.** The wait for the agent to leave `launch_pending` is `agent_host.launch_bound_secs`
  (default 25, clamped to 5..=50 so it stays under the transport limit). If the last poll still
  shows `launch_pending` with an `unknown` status, or no agent, HQ reads the pane's last lines,
  closes the host workspace and fails with the host, the harness, what the host reported and those
  lines. An agent whose last poll shows `launch_pending: false` is never closed. No row is
  written, so no session claims to be running. Any other failure between the workspace being
  created and the row being recorded (the agent lookup, the database write) also closes the
  workspace; if the close fails the error says so and names the workspace.
- **One launch per agent.** A second launch of the same agent name on the same host (a resume
  retried while the first is still waiting) is refused with "already in progress".
- **Disconnects.** `work_intake` and every launch (spawn, resume) run on their own
  task, so a client that drops the connection cannot skip the cleanup or leave a thread, a
  workspace or a claim behind. The bound above is what makes a real error likely
  to arrive before the client gives up. The one launch step that can still outlast the limit
  is accepting a vouched trust dialog (Antigravity), which waits up to 120 seconds.

`task_create` takes the same `external_id`: unique per space, 200 characters at most, a repeat
returns the existing task with `deduplicated: true`. The REST `POST /api/tasks` accepts it too.


#### Spawn limits outside a team

A `harness_session_spawn` that names no team used to skip every limit. It now checks
`agent_host.spawn_limits` before anything starts, and holds a lock until the start finishes, so
two simultaneous starts cannot both pass the cap. Sessions inside a team keep the
`agent_host.teams` limits.

- `max_live_sessions` (default 20, the same as `max_live_helpers`, clamped to 1..=500): running sessions that have no parent and
  whose agent is active (working, blocked, or not yet seen by a sweep). Sessions sitting idle or
  done do not count, so a host that keeps many idle sessions open is not locked out.
- `max_spawns_per_hour` (default 60, clamped to 1..=6000): sessions with no parent started in the
  last 60 minutes, running or ended.
- `max_live_per_harness` (default empty, each value clamped to 1..=500): a live cap per harness
  (lane), counted like `max_live_sessions`, for example `{copilot-lean: 3, agy: 20}`. A start on a
  full lane is refused with an error that says the lane is full, so a driving agent can route the
  work to another lane. A harness that is not listed has no cap of its own. The cap applies to the
  harness the caller named, before any quota fallback to another lane.
- `count_harness_in_global` (default false): global budgets leave harness spend out of their sum.
  Set this to true to make a used-up hard global budget stop starts too. An `origin:harness`
  budget is always checked.

A start is also refused when a hard (`action: block`) budget that covers harness spend is used up.
The error names the budget and the time it resets. Soft budgets (`notify`, `downgrade`) never stop
a start. A refusal is not a dead end: it files one owner card per rule ("Allow one more session
start?", dedup key `spawn-limit-ok:<rule>`, at most 4 waiting, 12 hours), and the error tells the
caller to make the same call again after the answer. One yes lets exactly one start through, past
the live cap, the hourly cap, a lane cap or a used-up budget alike; the limit itself stays as it is,
and a no is kept for as long as the card lives. Retrying while the card waits files nothing new.
With four cards already waiting, a refusal falls back to one inbox FYI per limit and period (per
hour for the caps, per budget period for a budget), so a loop retrying cannot flood the inbox.

#### One ceiling for every helper

`agent_host.max_live_helpers` (default 20, clamped to 1..=500) is the most helpers of every kind
that run at once: terminal sessions (a spawn, a delegation, a handoff, a handover, a review, a stack
job, a resume), the native `hq-edge` coder and in-process sub-agents. The count is the running
sessions that are not idle or done, plus the in-process runs that have started and not settled, plus
starts still in flight. The check lives in `harness_session/admit.rs` and is made in
`launch_session`, so a new way to start a terminal helper cannot skip it
(`tests/spawn_choke_point.rs`). A start past it fails with "no helper slot is free" and nothing is
started; the pipeline's refill queue retries such a start, and an in-process sub-agent waits in line
(up to 15 minutes, then it reports itself blocked). The `spawn_limits` and `teams` caps still apply
below it. A start from the main chat or a topic chat that meets the ceiling waits in line, and HQ
runs it by itself when a slot frees (`harness_session/helper_wait.rs`, section 11 of
`docs/TOPICS_CONTRACT.md`).

A delegation (`agent_delegate`, or a spawn made from inside a session) now goes through the same
quota plan and per-lane caps as a plain start: a lane at its block line, or full, is passed over for
the next lane of its fallback list that the delegator may use, and the reply says so (`fell_back`).
When every lane the team may use is full, the delegation waits.

Each team has a row in `teams` (goal, lead, folder, status), made when its root first delegates or
a client adds a session to it. Sessions carry its id as `team_id`, and so do in-process runs working
a task the team owns. `team_roster` shows the row, its live counts and the in-process runs beside
the sessions.

#### Roles and team templates

A role says what a helper is for: its purpose, command policy, whether it writes, which agents to
prefer (in order) and the model on each, and a short brief. Seven ship in code (`explorer`,
`planner`, `writer`, `builder`, `reviewer`, `verifier`, `fixer`); a file `Agents/<role>.md` in the
vault replaces one or adds one (front matter in `crates/hq-tools/src/roles/mod.rs`). Old names map
onto roles (`SubagentType`, `Purpose`, the `builder`/`reviewer`/`verifier` policies, the agent
verticals). `agent_delegate { role }` fills in whatever the caller left out; what the caller names
wins, and a role that only reads takes no `owns`. `team_template` lists the roles and three team
shapes (research squad, build pair, feature team, editable as `Agents/templates/<name>.md`), returns
a `plan.md` skeleton, and runs the formation gate on the parts a lead lists: fewer than two parts, a
chain, writers whose paths meet, or low value all answer "one helper". Nothing starts a team from a
template by itself.

### Refusing working directories

Every `cwd` must be an absolute path with no `..` component and none of `~`, `$`, a backtick
or NUL, so the string that was checked is the string the host receives.

A `cwd` shaped like a home directory is refused whichever host the session runs on, because
the agent stops at its folder-trust dialog there and nobody is watching: `/`, `/Users/<name>`,
`/home/<name>`, `/root`, `/var/root`, `/opt/hq`, the bare `/Users` and `/home`, and HQ's own
`$HOME`. Trailing and doubled slashes and letter case do not get past it. There is no
per-host home setting yet, so a home that is not shaped like one of these (say `/data/me`) is
only caught through `agent_host.spawn_cwd_deny`.

`agent_host.spawn_cwd_deny` is a list of path fragments. A `cwd` that contains any entry
(case-insensitive, trailing and doubled slashes ignored on both sides) is refused by
`harness_session_spawn`, `work_intake`, `harness_session_resume` and
`hq sessions spawn`, with an error naming the entry. It is empty by default. The match is on
the path as written, so a symlink into a denied directory is not caught, and a remote host's
paths are matched as text.

```yaml
agent_host:
  spawn_cwd_deny:
    - /clients/acme
    - /private
  handoff_cwd_allow:       # empty means the handoff key is unrestricted
    - /srv/projects
```

### Scoping an MCP client

Give an external client `AGENTHQ_HANDOFF_API_KEY` instead of the full key. It reaches the
read tools (except `harness_session_logs`) plus `task_create`, `task_update`,
`task_comment_add`, `harness_session_spawn` and `work_intake` (see
`docs/security/WEB_AUTH.md`). It cannot stop, resume, relink, re-goal, send to or read the
output of sessions, delete tasks or write the vault. Send and logs are withheld because the
registry does not record which key started a session. It can also ask HQ's own chat agent a
read-only question with `hq_ask` (see `docs/MCP_ASK.md`), which is not a harness session. That
reply's session has the session-log, the host and file-reading tools removed, so the key cannot read
through HQ what it cannot call.

**This key is code-execution equivalent.** A spawned `claude-code` session runs with
permissions skipped, on any host and `cwd` the deny list allows. Set
`agent_host.handoff_cwd_allow` to the directories the client may use: a call that arrived on the
handoff key must then have a `cwd` in or under one of them (the gateway marks those calls, a
client cannot set the marker). Left empty, treat the key as shell access to those hosts as
described under "Security model".

### Folders the owner approves

A claude.ai connector, or the handoff key while `handoff_cwd_allow` lists anything, that asks for
a `cwd` outside its folders does not get a dead end. HQ files an approval request for that folder
on that host (your chat, the web inbox and a push notification), and the spawn or handoff call
waits for your answer:

- Approve within the wait and the session starts in that same call. The folder, with everything
  under it, is then allowed on that host until you revoke it.
- Dismiss and the call fails at once saying you declined. The caller is not asked again until the
  request expires (24 hours).
- No answer within the wait and the call fails with an error that starts `BLOCKED: no session was
  started`, telling the caller to say it is waiting on you and to call again with the same
  arguments. Each call waits again, so a caller that keeps calling starts the session as soon as
  you approve. Nothing about the error reads as a started session.

The wait is 55 seconds less `launch_bound_secs`, at most 30 seconds, so the launch that follows an
approval still finishes inside an MCP client's one-minute limit. One caller may have at most 5
requests waiting. Home and root folders and anything `spawn_cwd_deny` matches are refused before
any request is made.

Approving is an owner action (the chat button, the web inbox or `hq queue approve`, all signed with
the install key); no MCP key reaches it. The live grants are listed at `GET /api/session-folders`
and revoked with `DELETE /api/session-folders/<id>`, both behind the web credential.

Keys sent to a session (`keys` on `harness_session_send`, `host_send` and the REST
endpoint) must be logical names matching `^[A-Za-z0-9][A-Za-z0-9+_-]*$`, at most 32
characters, so a key can never be read as a host flag.

## Watching and driving from a web chat

A session launched or linked from a web chat is watched by that chat (`owner_thread`), and
`harness_session_watch(session_id)` makes a chat watch any session. The chat header shows
"Watching N", with each session's task, live agent status and a Drive switch
(`/api/threads/{id}/sessions`, `/api/harness-sessions/{id}/drive`, `.../unwatch`). On a
phone the same panel shows under the chat header with 44px controls. The phone's eye button counts
and lists only the sessions that run now (an ended session is history, in the Helpers page), shows
how many of them wait on an answer, and is hidden at zero.

A driven session that is stopped and resumed (the restart a sandbox grant needs, a host restart, a
resume by hand) comes back driven: `registry::relaunch` restores Drive when the only reason it went
off is `SESSION_ENDED`, which `set_status` records only for a session that was driven. A switch the
owner or a guard turned off carries no such reason and stays off, and so does a goal that no longer
passes the gate. The supervisor sweep heals any running session left in that state
(`registry::restore_lost_drives`). A relaunch also re-arms the one-wake-per-nudge rule, because the
restart is an instruction to the helper and its finished turn must reach the chat.

**Drive is always on.** HQ drives every helper it starts, and nobody switches it: there is no
setting, tool argument, REST route or panel switch for it (`harness_session_mode`,
`POST .../drive`, `drive: false`, `agent_host.drive_new_watches`, `drive_after_untrusted_reads` and
`drive_team_workers` are gone; an old config file that still names them loads fine and is
ignored). What HQ keeps are its own limits, which pause Drive and bring it back by themselves:

- A goal or definition of done too thin to judge completion by is filled in, never a reason to
  stop (`harness_drive_gate::repaired`): the earlier passing text is kept, else a goal is made
  from the helper's label or task and a standard definition of done. `harness_session_goal`
  reports `goal_filled_in` when that happened.
- The driven-session cap (`agent_host.max_driven_sessions`) queues the rest, and the slot
  rebalancer (`session_driver/slots.rs`) gives a slot to the next helper as one frees. A helper
  that gave its slot up for idling is promoted again as soon as it is working or blocked.
- A task that is complete or a session that ended ends its Drive. Budget, key-allowance and
  no-progress stops first try to hand the work to another lane (`hand_stuck_helper_over`) and only
  then pause with a notice that says HQ drives it again as soon as it can.
- A helper started over the handoff key, a claude.ai connector or an `hq_ask` reply is not
  driven, so an outside caller cannot fill the cap and starve the owner. A hand-started agent
  attached with `harness_session_attach` is observed until it has a goal, then driven.
- An owner turn that has read outside text still starts watches with Drive on. This is an accepted
  prompt-injection risk, by the owner's decision: the goal gate, the
  nudge and loop limits and the driver's ask-in-chat rules do not change, and Drive never marks a
  task complete. Changing a goal or answering a dialog from such a turn stays refused.
- Every Drive-on HQ chooses records a `drive_on` event with actor `hq` and posts one fixed-text
  notice in the chat.
- A turn the session driver started never starts a new watch driving.

Sessions already watched when this default shipped keep their stored switch; nothing is
backfilled.

A watched session sends nothing to Telegram, Discord or the value bus. The supervisor turns
each finished turn, block and exit into a durable wake on the row (`pm_wake`), and the web
server's session driver (`crates/hq-web/src/session_driver.rs`) answers it in the chat:

- **Watching only.** A short update names the session, what happened, where its task stands and
  why Drive is off. It never quotes the screen. A need starts with `Needs you:`; news does not. A
  second finished turn is not announced again until something else has been said about the session.
- **Driving.** HQ runs a turn in the chat as the session's project manager: it reads the
  session, then sends the next instruction, approves a permission prompt, resumes an exited
  session, or leaves a working one alone, all toward the linked task's goal. It asks you in
  the chat instead of acting when the step is outside the task, destructive, touches
  credentials, deploys to production unless the task says so, or spends money. It never
  marks the task complete. Its reply is one line: `Sent to <session>: ... Continuing.` or
  `Needs you: <the one specific question>.` A driven session also gets a check-in every
  `agent_host.driver_checkin_minutes` (default 30) while it runs and its host answers, to catch
  an agent that is stuck. There is no turns-a-day count: a session drops back to updates only while its
  lane is out of allowance (until the window resets or HQ hands the work over), or at a runaway backstop of
  480 driver turns in a day, which means a loop and not work.
  A chat that is archived or deleted lets go of its sessions, whose events return to the
  relay. The limits in "Limits on driving" below stop a session that keeps being nudged.
  These turns are ordinary chat replies tagged with the session, so their tool calls show
  exactly what HQ sent. Stop ends one like any reply.

A wake is claimed before it is acted on, and a chat with a reply already running is retried
on the next pass (every minute, or at once when the supervisor writes a wake in the same
process). If the web server is not running, wakes wait on the row. Driving approves prompts
after reading pane text, which can carry instructions planted by content the agent read;
turn it on only for sessions whose work you would approve yourself.

### Slots, passes and the fleet roll-up

A pass of the driver runs every minute, whenever the supervisor writes a wake in the same process,
and whenever any chat turn ends. A wake that arrived while its chat was mid-reply is therefore
answered when that reply ends, not up to a minute later. The turn map still decides who starts a
turn, so a pass cannot start a second one in a busy chat.

Each pass also tidies the slots counted by `agent_host.max_driven_sessions`: a driven session
that has reported idle or done with nothing happening for `agent_host.driver_idle_release_minutes`
has Drive switched off (the chat gets one notice and the reason shows in the panel), and then the
oldest observe-only session with a goal that passes the drive gate takes any free slot. Only a
session the cap itself held back (a default-on watch that started observing, `drive_off_reason`
starting "HQ already drives") is promoted: one you switched off by hand, one an MCP client, an
`hq_ask` or a connector started, and one released for idleness stay as they are. A session another
chat drives is never touched. A slot also frees when a driven session exits, or when a guard or
the task ending switches its Drive off.

`harness_fleet_status` (read-only) answers "what needs me" in one small reply when many sessions
run: counts by registry status and by live agent status, the blocked sessions (at most 10, longest
wait first, with the dialog kind and number for `harness_session_pending`, the task and the team
root), the driven sessions against the cap (at most 20 named), and `list_hides`, the number of
rows `harness_session_list` leaves out past its 50. `harness_session_wait` still takes at most 10
sessions at once; use the roll-up to pick which.

### Limits on driving

What wakes a driven turn: a finished turn, a block or an exit that the supervisor turns into a
wake (`pm_wake`), and a check-in every `agent_host.driver_checkin_minutes` while the session runs.
What used to stop it: the model deciding the goal was met, and a fixed count of driver turns a day (48, now the lane's allowance and a 480 runaway backstop). A model
that judges an unreachable definition of done (a physical-device test, say) as unmet kept
sending another wrap-up instruction, each answered by a finished turn that woke it again.
These limits do not depend on the model deciding to stop. Each one switches Drive off, posts
one notice in the chat (fixed text, never pane text), records a `drive_off` event with actor
`guard` in `harness_session_events`, comments on the linked task, and keeps the reason on the
row (`drive_off_reason`, in the sessions payload and shown under the Drive switch):

| Limit | Default | Setting |
|-------|---------|---------|
| Instructions (text prompts and resume prompts) the driver sends one session, counted since the user last switched Drive on. Claimed in one conditional write before the send, so parallel calls cannot overshoot, and handed back if the send fails. `harness_session_send` and `harness_session_resume` in a driver turn refuse past it, and `host_send` is removed from driver turns so it cannot go around it | 8 (1 to 100) | `agent_host.driver_nudge_budget` |
| Key presses (permission dialogs, menus) the driver sends one session, on the same terms but a separate, larger allowance so a task with many dialogs is not cut off | 40 (1 to 500) | `agent_host.driver_key_allowance` |
| Finished turns in a row that show no new tool activity on the screen the supervisor stored (`Bash(...)`, `Update(...)`, `Ran ...` lines). A tool line the last turn did not show, or one shown more times, counts as work, so re-running a test is not a stall. A finished turn that follows something other than a driver instruction (you typing in the chat) is not judged. A harness that prints none is never judged stalled; the budget covers it | 3 (2 to 20) | `agent_host.driver_no_progress_limit` |
| The driver's next instruction is the one it already sent this session (same words, ignoring case and punctuation) and the last finished turn showed no new tool activity. The send is refused with a message telling the driver to say `Needs you:` instead; nothing is counted. Only a fingerprint is kept, never the text | on | none |
| The linked task is complete, or, for a helper that does the task's work, is at ready for review or blocked at a check-in while the agent is not working (a working agent means someone is typing in the pane). A task at to do, and a reviewer's or monitor's task, are not a stop. A finished turn itself moves the task to ready for review, so that is not a stop | none | none |
| The session exited or was stopped (Drive goes off in the registry write, and the exit is reported as an update) | none | none |
| Running sessions HQ drives at once. A watch past it waits for a slot and says so; HQ promotes it as one frees. Twenty by default, the helper ceiling, so every helper in a team can be driven and the 21st waits: each driven session costs a full agent turn on the chat model per wake, and the instruction budget above ends a session's Drive after 8 instructions, so twenty sessions cap near 160 steering turns between your top-ups | 20 (1 to 500) | `agent_host.max_driven_sessions` |
| Minutes a driven session may report idle or done, with no event, wake or driver turn, before it gives up its slot (the session keeps running; HQ drives it again as soon as it is working or blocked). 0 turns it off | 180 (0 to 10080) | `agent_host.driver_idle_release_minutes` |
| Times HQ is asked to decide on a helper that is done and idle (the finished turn's own wake is the first; a helper that says `report_done` counts the same). 0 or 1 sends only that first ask | 3 (0 to 10) | `agent_host.settle_pings` |
| Seconds between those asks | 30 (10 to 600) | `agent_host.settle_ping_secs` |
| Minutes after the finished turn at which a helper HQ did not decide on is closed. 0 never closes one | 10 (0 to 1440) | `agent_host.settle_close_minutes` |
| Running sessions started by an MCP client with no chat (`harness_session_spawn`, `work_intake`), recorded in `harness_sessions.origin`. Lower than the rest on purpose: these are the sessions outside text can start | 10 (1 to 500) | `agent_host.max_mcp_started_sessions` |
| Running sessions started from a chat an `hq_ask` created, including by handoff | 20 (0 to 100) | `agent_host.max_ask_spawned_sessions` |
| Full-mode `hq_ask` questions waiting at once | 2 (1 to 10) | `agent_host.max_full_asks` |

Known harmless prompts are not left to the model. Claude Code's optional feedback survey
(`How is Claude doing this session? (optional)` with `0: Dismiss`) used to stall a driven loop
until a person pressed `0`. The supervisor (`harness_session::dismiss`, called from
`session_supervisor.rs` on its minute sweep) now dismisses it by text match, not judgement:

- Both exact lines (the title and `1: Bad  2: Fine  3: Good  0: Dismiss`) must sit within the last
  12 non-empty lines of the screen, so the same words in older scrollback are ignored. The screen
  is read again just before the key goes out, so a survey that already closed gets no stray `0`.
- The key is the constant `0` (a bare `0` works with `agent send-keys` on a real claude-code
  session). A tail that shows a dialog needing a human is never touched: `do you trust`, `do you
  want to`, `would you like`, `permission to`, `requires permission`, `enter to select`, `esc to
  cancel`, `(y/n)`, `allow this`, `no, exit` and `yes, proceed` all veto. The word "permission"
  alone does not, because Claude's bypass-mode footer (`bypass permissions on`) always sits in
  the tail. A prompt without a recognised dismiss option is never answered, and trust dialogs
  still default to "No, exit" and are reported.
- Nothing is typed while the host reports the agent `working` (the text would be the agent's own
  output), and nothing is typed when the input line below the survey holds any text. The input
  line is recognised by its glyph: Claude Code's `❯` (U+276F), `>`, or either inside a `│ … │`
  box. A ghost suggestion looks like a draft and cannot be told apart from screen text, so it
  counts as one and the survey is left for a person.
- After a dismissal the supervisor remembers a hash of the screen tail
  (`harness_sessions.last_dismiss_tail`). If the next sighting has the same tail, the key did
  nothing: HQ types nothing more, records a `dismiss_cap` event ("prompt did not close") and
  posts the same single notice as the cap. Together with the draft check, a survey lookalike
  can cost at most one stray `0`. Switching Drive on clears the hash.
- Host calls are bounded: at most one screen re-read and one key send per session per sweep, each
  with a 3 second timeout. The screen is read again just before the key goes out, so a survey
  that already closed gets no stray `0`. A send the host refused is handed back; a timeout or lost
  connection keeps the claim spent (the key may have landed, and a second `0` could reach the
  input box).
- A finished turn is never silenced by a dismissal: its alert and driver wake fire as usual,
  even if the host changes the session's state after the keypress. Only the blocked alert the
  survey itself caused is skipped.
- Only sessions with Drive on and a watching chat. An observe-only session is never typed into.
- Dismissals have their own counter (`harness_sessions.dismissals`, refilled when the user
  switches Drive on) and cap of 5. They spend neither the instruction budget nor the key
  allowance. The sixth sighting sends nothing, records a `dismiss_cap` event and posts one notice.
- Each dismissal is a `prompt_dismissed` event with actor `guard`; the linked task gets one
  comment per session, not one per dismissal.

A second finished turn with no instruction sent since the driver last answered one is posted as
a plain update, not driven. Anything other than the driver sending the session something (the
user typing in the chat, the Sessions page) re-arms that. Notices never create a wake.

A guard stop that is about the helper being stuck (instruction budget, key allowance, no
progress) first asks for a handover to another lane. When that cannot move the work, Drive
pauses and the budgets stay as they were: they refill only when the owner sends the helper a
message by hand.

Driver turns (the session driver, not sub-agent follow-ups) may not start, hand off, attach or
link sessions, and cannot type into a pane except through the metered tools. Attach and link are
also refused in `hq_ask` replies. Sessions started over the handoff key never start driven. After a guard stops Drive, the
session keeps running untouched and later events arrive as ordinary updates.

A handoff or spawn is driven from the start, bounded by the limits above.

### A driven lead and its workers

A worker a driven lead brings in (`agent_delegate`, or a spawn from inside a session) joins its
root's chat and is driven with it (`origin::inherit_team_watch`, with an audit event
`drive_on` by `hq` saying it was inherited; no chat notice, so a team of five is not five notices).
Only the chat and the switch carry over, never a launch option, a sandbox approval or a grant.

Who answers what, so a worker is never steered twice:

| Event on a worker | Who hears it |
|---|---|
| Finished a turn | Its lead, by the existing message. The chat is not woken and nothing goes to the inbox while the lead is running. With no lead running it falls to the chat |
| Blocked at a dialog, or `report_blocked` | The lead is told, and the chat is woken: a lead agent cannot read a dialog the way HQ can. HQ answers only inside the ask-before rules |
| Stalled or exited | The chat, as for any driven session |

One switch governs the team: switching a lead's Drive off (the panel, a guard or the task ending)
stops every driven worker below it with the reason "Its lead is not driven", and switching it back
on restores only the workers that reason stopped, while their goal still passes the gate. A worker
a guard stopped on its own stays off. A worker holds no slot under `agent_host.max_driven_sessions`
and gets no check-ins; each keeps its own instruction budget, key allowance and no-progress streak.
The relay hop cap still applies to every message in the chain. The driver prompt for a worker
names its lead and tells HQ to leave the work to it.

### Sessions HQ spawned start sessions only as their team

Every pane HQ launches has `HQ_SESSION_ID=<session id>` in its environment. An MCP client in
that pane can pass it on, and the gateway then marks the call as coming from an HQ-spawned
session (the marker only adds restrictions, so the caller cannot gain anything by setting or
omitting it). A marked call to `harness_session_spawn`, or one that names its session in
`from_session`, becomes a delegation from that session: the new session is its worker, on a
sub-task, in its folder and host, under the team limits in `agent_host.teams` (see "Delegating" in
`docs/AGENT_MESSAGING.md`). A marked `work_intake` is refused, and `hq_ask` is refused
in `mode: full` (`read_only` still works).

- **HTTP `/mcp`**: the client config sends header `x-hq-session-id` filled from the variable.
  In the Claude Code MCP entry for `agent-hq` (verified against Claude Code 2.1.x on 2026-10-04:
  it expands the variable in HTTP headers, and a blank value arrives as an empty header):
  `"headers": {"x-hq-session-id": "${HQ_SESSION_ID:-}"}`. A blank value means no marker. A live
  session started by HQ with this entry was refused `hq_ask` in full mode. Add the header to every Claude profile's `agent-hq` entry
  (`~/.claude.json`, and `.claude.json` in each `CLAUDE_CONFIG_DIR`); HQ does not edit client config.
- **stdio `hq mcp`**: reads `HQ_SESSION_ID` from its own environment when the client passes it on.

A marked call also cannot use `harness_session_resume` or `config_edit`, and can type
(`harness_session_send`, `host_send`) only into its own session.

**This depends on that client config, which HQ does not write, so containment fails open
without it**. HQ does not pass a per-pane `--mcp-config`. Without the marker
these caps still hold, whatever the client says about itself: a watch past
`agent_host.max_driven_sessions` does not drive; a session started from a chat that `hq_ask` created
never starts driven, and is capped at `agent_host.max_ask_spawned_sessions`; sessions an MCP client
starts with no chat are capped at `agent_host.max_mcp_started_sessions`; full-mode asks wait at most
`agent_host.max_full_asks` at a time; an `hq_ask` reply loses `config_edit`.

### The Workbench page

The Workbench page (`/sessions` in the web app, named Sessions before) lists every registry row with its task, host, goal, live agent
status and whether its host answers (an unreachable host shows "host unreachable", never
"exited"). Picking one shows the pane text (refreshed every 3s), a prompt box, the keys that
answer a dialog, an Adopt button, and the command that lists the agents on that machine
(`hq host status`, or `ssh <host> hq host status` for a remote host; the page notes that this
assumes the host name is an ssh alias on your machine). `ctrl+c` sits apart from the other keys and needs a
second tap. A task's drawer lists its sessions and links here. All of it sits behind the same
web auth as the rest of `/api`, and a request that changes a session must also carry `X-HQ-Client`
(the web app sends it; scripts must add it, or get a 403). Errors the
endpoints do not recognise are logged and answered generically, never with ssh or the host stderr.

- `POST /api/harness-sessions` starts an agent: `{harness, host?, folder?, new_folder?, prompt?, label?,
  purpose?, branch?, task_id?}`. `task_id` (an id or display id) makes that task the record of the work,
  as `harness_session_spawn` does; a missing, archived or complete task is refused before any folder is made.
  The folder is resolved on the computer that runs the agent and must be inside its HQ folder
  (`~/Documents/HQ`; `GET /api/workbench/hosts` reports it, `GET` and `POST
  /api/workbench/hosts/{host}/dirs` browse and create folders there). The agent always starts in
  an approval mode. `POST .../{id}/stop`, `/resume`, `/rename` and `/archive` manage a session;
  an archived session leaves the default list (`include_archived=true` brings it back) and only a
  session that is not running can be archived. All of these need `X-HQ-Client`.
- `GET /api/harness-sessions?task_id=&status=&host=&include_archived=` is the `harness_session_list` set as full
  rows plus the task and goal (the tool itself answers with compact rows unless `verbose` is true). `GET /api/harness-sessions/{id}` is one row, live.
- `GET /api/harness-sessions/{id}/screen/stream?lines=N` is the same screen as server-sent events: a
  `screen` event on connect and again only when it changes, an `end` event (`stopped`, `time` or
  `unavailable`) when the session is not running any more or after 15 minutes, and a keepalive
  comment every 15 seconds. At most 8 views are open at once (503 beyond that); the page falls back
  to polling. `screen?styled=true` adds color as ANSI escape sequences when the host can give them
  (`styled` in the reply says whether it did; a stored snapshot is always plain).
- `GET /api/harness-sessions/{id}/screen?lines=N` (default 80, at most 500) reads the pane
  while the agent runs and returns the last stored snapshot after it ends (`source`). A live
  read is one host call (one ssh round trip on a remote host). Concurrent reads of one
  session share a single in-flight call, and a live result is reused for about a second;
  a failed read or a stored-snapshot answer is never reused, and a send, stop or resume
  drops what is held. A session the registry no longer lists as running is answered from its
  snapshot without calling the host. A live answer also carries `host_source` (`recent-unwrapped`
  or `visible`; null for a snapshot). While an agent is working, the host refuses a `recent` read
  of more than about 25 lines with `agent_not_idle`; `ScriptedHost::read` then retries that one
  error once as `--source visible` with the same line count, so the page and the supervisor
  stay live instead of falling back to a stale snapshot. Other errors (`agent_not_found`, an
  unreachable host) are not retried, writes never take this path, and idle agents keep the
  deep `recent-unwrapped` read. The supervisor was left on the same read rather than moved to
  `--source detection`: `detection` is the host's own classifier input with no documented wrapping
  or depth contract, and the stored snapshots and progress hashing assume unwrapped text. The page waits for each response before polling
  again and backs off (up to 30s) while requests fail.
- `POST /api/harness-sessions/{id}/send` takes exactly one of `text` or `keys`, with the same
  rules as `harness_session_send`: text is refused with a 409 while the agent waits at a
  dialog, and a session that is not running or whose host is down is refused too. Each send
  is a `sent` row in `harness_session_events` (key names, or the length of the text, never
  the text itself).
- `POST /api/harness-sessions/{id}/adopt` with an optional `thread_id` makes that chat watch
  a session nobody watches, or creates a chat named "Session: <label>" when omitted. It
  starts observation-only. Repeating it, or naming the chat that already watches it, changes
  nothing; a session another chat watches is a 409 until that chat unwatches it.

### Goal and definition of done (the drive gate)

HQ steers a session only while it can state what the session is for and how anyone could
tell it is finished. Both live on the session row (`goal`, `done_criteria`, migration 063),
for tracked-task and ad hoc sessions alike. Set them with `goal` and `done_criteria` on
`harness_session_spawn`, with `harness_session_goal`, or from the web panel
(`POST /api/harness-sessions/{id}/goal`). A session spawned or linked with a `task_id` and no
goal takes the task's title and description as its goal; the definition of done always has to
be stated.

The gate (`hq_db::harness_drive_gate`) is deterministic, no model involved. Each field must be
non-empty, not a placeholder (`TBD`, `when done`, `it works`, ...), and have minimum substance
(goal: 4 words and 20 characters; definition of done: 3 words and 15 characters), and the
definition of done must not just repeat the goal. When the gate fails, HQ stays
observation-only and the refusal names what is missing, in the tool result, the REST 409 and
the Watching panel. Editing the goal so it no longer passes switches a driven session to
observing on the spot, and the driver re-checks before every turn. The driver prompt carries
the goal and definition of done. A session that exits or goes idle has not thereby met its
goal: the task moves to review at most, and a person completes it.

Every goal change, drive change, refusal and attach is a row in `harness_session_events` with
the goal and criteria in force at the time (`registry::list_events`).

### Attaching and switching mode mid-chat

- `host_agents` lists what the host runs, including agents started by hand.
  `harness_session_attach(agent, host)` starts tracking one and makes the chat watch it,
  observation-only. An agent already tracked is reused, and another chat can take it over
  (Drive off). An unreachable host or a missing agent is an error and records nothing.
- There is no tool that changes Drive. HQ drives every watched session by itself
  (`harness_session_goal` fills in thin text and starts Drive for a watched, running session).
- `harness_session_stop` is the only tool that ends an agent. After a resume the row keeps its
  goal and HQ drives it again.


### Wake on a clean close

A driven helper that says `report_done`, or exits, with its task at `ready_for_review` or `complete`
starts one follow-up turn in its owning chat (`crates/hq-web/src/session_driver/chain.rs`). The turn
is told the close summary (the helper's words, bounded and marked as data), the session's branch and
head commit, the task and its status, and the open tasks in the same initiative whose only remaining
blocker is this one. Nothing chains when the helper failed (task not at review or complete), was
stopped, is lost, is not a worker on the task, or is observed (Drive off by the owner, the gate or a
guard other than the session ending). A session chains once, and a chat runs at most
`MAX_CHAIN_DEPTH` (5) chained turns since the owner last wrote in it; at the cap the chat gets one
`Needs you:` line. The turn runs under the usual governance: a push, `pr_merge` or `sandbox: "off"`
still stops at its approval card.

### Carrying on with what you asked for

A helper is usually one step of a longer ask. So the turn that follows a helper that finished,
exited or reported itself blocked (the drive turn, the chain turn and the turn after a review
verdict) also quotes your latest messages in that chat from the last 36 hours and the end of HQ's
own reply that named the helper, and tells HQ to take the next step in the same turn
(`crates/hq-web/src/session_driver/carry_on.rs`). Messages from HQ, an MCP client or somewhere else
are never quoted as yours. Team workers get none of it: their lead takes the next step. Approval
cards and refusals are unchanged, so a driver turn still cannot start a helper by itself and offers
it as a one-tap reply instead. A review you asked for is the one exception, below, and HQ's own code
starts it, not the turn.

### A review you asked for

When what you typed asks for a review of the work ("review it and open the pull request", "get it
reviewed", "with a code review"), HQ starts the reviewer itself once the helper's work is done, with
no tap (`crates/hq-web/src/session_driver/pipeline/asked.rs`). "review my inbox", "ready for my
review", "I'll review it myself" and "no review needed" start nothing, and your latest word on it
wins. Only messages you typed count.

- It is one reviewer of purpose `review`, which reads and writes nothing: a committed branch in a
  detached worktree, uncommitted work in the builder's folder.
- The verdict comes back to the chat, which carries on with the ask. HQ publishes nothing and starts
  no fix by itself, and every push and merge asks as before.
- After fixes it reviews again, at most three reviews of one helper's work.
- Goal steps (the goal has its own check), team workers and helpers you stopped get none. Work a
  job card or repository grant covers already goes through the pipeline's own review.

## Asking for sandbox access (`sandbox_request`)

A helper under the strict sandbox that needs something outside its wall calls `sandbox_request`
instead of working around the denial. It names one resource: `fs_write` or `fs_read` with an absolute
path, `loopback` with a port, or `egress` with `host[:port]`. The session is the one the MCP gateway
attested; the helper's `reason` is shown to the owner as its own words and never decides anything.

`hq_core::grants::classify` decides from the typed request and the access profile the task opted into:

- **Approve** when the path is inside the session's worktree or a profile directory, the port or host is
  listed in the profile. The grant is stored in `sandbox_grants` and the session restarts (resumed, same
  conversation) when its turn ends, because a sandbox cannot be widened on a live process. Every launch
  of the session reads its active grants back (`LaunchRequest.grants`).
- **Approve by HQ's own policy** (`agent_host.autonomy`, on by default) a request that is routine for the
  helper's project and matches no deny-list: a registry or host a toolchain preset lists
  (`registry.npmjs.org`, `crates.io`, `pypi.org`, `pub.dev` and the rest of the starter profiles, plus
  `autonomy.allow_hosts`), a build cache a preset lists, `/tmp`, a test port that is not HQ's, adb's,
  Ollama's or SSH's, and a path inside the helper's own worktree (inside the repository, when it works in
  one that sits in a work folder). The grant is logged as decided by policy and the owner is not asked.
  The deny-list never approves a secret by name (`.env*`, `*secret*`, `*.pem`, ssh keys, tokens), `.git/hooks`
  or `.git/config`, anything in `autonomy.deny_paths` or under `autonomy.deny_hosts`, a raw address or
  `localhost`, and never overrides a refusal or a saved login. `hq_core::grants::auto` is that policy.
- **Ask** for anything else: an inbox item (`source: sandbox-grants`) the owner approves or dismisses.
  The helper does not poll: the session supervisor applies the answer, from any surface, once the
  helper is idle. An approval restarts it, a decline is sent to it as a message (once; neither moves
  the task's status). A standing rule added
  while other requests wait approves the ones it covers and clears their cards. Calling again with the
  same arguments still returns the answer (an agent whose idle state the host cannot read needs to).
  A declined request is not asked twice; three declined or refused requests stop further ones.
- **Ask the owner, every time,** for a read of exactly `~/.azure`, `~/.kube`, `~/.aws`,
  `~/.config/gcloud`, `~/.config/gh`, `~/.config/gws`, the Vercel folder (`com.vercel.cli`),
  `~/.cargo/credentials.toml`, `~/.pypirc` or `~/.terraform.d/credentials.tfrc.json` (see "Cloud logins" below). No profile and no standing rule covers it.
- **Refuse**, without asking anyone, for other credentials (ssh and signing keys, browser data, anything inside a login
  folder), HQ's own files, other agents' state, the home directory and its parents, `..`, relative paths
  and port 0.

Before a helper starts, HQ lists its folder (three levels, `node_modules`, `target` and `.git` skipped) and
attaches the toolchain presets its project files call for (`Cargo.toml`: `rust-build`; `package.json`,
`bun.lock`, `pnpm-lock.yaml`, `yarn.lock`: `node-build`; `pubspec.yaml`, `build.gradle*`: `mobile-dev`;
`pyproject.toml`, `requirements.txt`, `uv.lock`: `python-build`), so the registry or cache is already open.
Under HQ's sandbox a helper's `TMPDIR` is `<worktree>/.hq-tmp` (kept out of git through `info/exclude`), and
Codex is started with `-c sandbox_mode="danger-full-access"` so it does not try to nest its own Seatbelt
inside HQ's. Each is a switch in `agent_host.autonomy` (`presets`, `scratch_tmp`, `auto_grants`, and
`enabled: false` for all of it).

**Starting a helper in a work folder asks nobody.** A Claude connection or the handoff key may start a
helper in a work folder (`~/Documents/GitHub`, `~/Developer`, `~/Projects`, `~/code`, `~/src`,
`~/Documents/HQ/worktrees`, plus `agent_host.host_run_work_roots`) without a folder card
(`autonomy.silent_spawn`); every other folder still asks once. A helper start, resume or handoff
approval card never buzzes the phone: it waits in Needs you, and what rings is the outcome, a real dead
end or a gate at the outer boundary (merging, spend, outside messages, deletes, secrets). Folder and
sandbox requests that HQ's policy leaves to the owner share one notification slot ("Helpers need
access"), so a team of three helpers is one buzz that the newest replaces. The `hq/*` push and the pull
request are `harness_session_publish`, which already runs without a card unless `publish.ask_first`.

The owner opts a task or session in with `hq grants profile [--task] <id> <profile>` (nothing a helper can
write does it: a task tag or a note does not). Profiles are `agent_host.grants.profiles` and nothing is
enabled until the owner writes one:

```yaml
agent_host:
  grants:
    profiles:
      mobile-dev:
        writable: ["~/.gradle", "~/.pub-cache"]
        readable: ["~/Library/Android/sdk"]
        loopback_ports: [5037]
        egress: ["pub.dev", "dl.google.com"]
```

A helper that needs a host but does not know its exact name calls `sandbox_denials`, which lists what its
session's egress proxy refused recently (host, port, reason). File and local-port denials are not
collected: the helper's own tool errors name the path or port. A refusal by the command policy (for
example `env`) is not a sandbox grant: the helper reports it, and brokered commands are a later stage.

Standing access, so the owner never edits config or binds profiles: the inbox card for a request
answers `approve` (this session), `allow_task` (every session on the task), `allow_repo` (every session
in the repository, the folder a worktree was made from) or `allow_starter` with `starter` set to
`azure-dev`, `mobile-dev`, `node-build`, `rust-build` or `terraform` (the toolchain caches and registries
HQ ships, for the repository; `azure-dev` is the sign-in and management hosts of Azure, `terraform` the
provider registry and release hosts). They go through `POST /api/notifications/{id}/action` with `{action, starter?}`. Each leaves
rules in `sandbox_grants` (`task:<id>` or `repo:<root>` scope; resources with `~` mean the session
computer's home), and a later request one of them covers is approved without asking, after the same
checks (credentials and HQ's files are never opened, whatever a rule says). `GET /api/sandbox-grants`
adds `suggested_starter` to a waiting request, and `suggested_action`, the answer a card should
put first: `allow_repo` for anything but a saved login (one tap teaches HQ the repository for 90
days), `approve` for a login or a request with no known repository. A repository's standing rules
are in every new session's launch, so a helper there starts with them and never restarts for
them. `node-build` also allows any local port (dev servers and test runners such as Turbopack,
Vite and Vitest; the protected local ports stay closed) and Google Fonts
(`fonts.googleapis.com`, `fonts.gstatic.com`) for `next/font/google`. `GET /api/sandbox-grants/rules` lists the rules (revoke with
the grant revoke route), `/starters` lists the shipped sets, `/summary?days=7` counts what HQ approved by
policy, approved for the owner, asked, declined and refused (counts only, on this device).

A build tool or test runner that talks to its own local process on a random port (Gradle's client to its
daemon, Flutter's test runner to its listener) needs `sandbox_request` with capability `loopback` and
resource `ephemeral` (also `any`). On macOS the sandbox can allow one local port or all of them, never
a range, so the grant opens every local port and closes `hq_core::grants::PROTECTED_LOCAL_PORTS` (HQ's
web server, the host gate, the bridge forwards, adb, Ollama, SSH). A service on a port not in that list
is reachable, so the card says plainly what it allows; it is in no starter set and a profile approves it
only with `loopback_ephemeral: true`, otherwise the owner is asked. Requests through the egress proxy
are limited to ports 49152 to 65535 (`EPHEMERAL_RANGE`). Under bubblewrap the sandbox's loopback is its
own, so the grant adds nothing there.

Owner routes (web credential only, never an MCP key or a helper token): `GET /api/sandbox-grants[?session=<id>]`,
`POST /api/sandbox-grants/{id}/revoke`, `GET /api/sandbox-grants/profiles` (each configured profile with `~`
resolved and credential paths dropped), and `POST /api/sandbox-grants/profile` with
`{scope: session|task, id, name}` (`name` a configured profile or `none`). A request waiting for you is the
inbox item (`source: sandbox-grants`) answered through `/api/notifications/{id}/action`.

Paths, symlinks and the home directory are resolved on the computer the session runs on, not where HQ
runs: the broker asks that computer's host (`host.realpath`). A host that predates this answers nothing,
and the helper is told to update the host instead of being decided blind. `~` in a profile means the
session computer's home.

`hq grants list` shows every request and how it was decided; `hq grants revoke <id|session>` revokes.
Taking back a grant a running session was started with (here, in the apps, or by revoking the rule that
approved it) owes that session a restart: on the next sweep after its turn ends HQ stops it, resumes it
without the access and tells it why (`sandbox_grants::taken_back_due`). A session that cannot be resumed,
or that has sub-helpers running, is left alone and tried again on later sweeps, so it keeps the access
until then or until it is stopped. Three things still wait for the session's next start: a standing rule
it was started under, a profile binding, and a grant that reached its time limit. Plan and what is still to come (owner prompts in
the web and Android apps, denial diagnostics, brokered commands and devices):
`docs/plans/delegated-sandbox-grants.md`.

## Closing a finished helper (`report_done`, `harness_session_keep`)

A helper that is done and idle is not left running, and HQ never waits for the owner to ask whether
it finished. It works like this, for helpers a chat drives (a helper nobody drives, or one the owner
switched Drive off for by hand, is the owner's to close):

1. **The helper says it is done.** `report_done` (open to every helper) takes a `summary`, the
   `artifacts` it produced (vault paths, files, branches) and, when something it meant to save could
   not be saved, `not_saved`. A non-empty `not_saved` is recorded as `report_blocked` (kind `files`),
   not as a finish, so a result that never reached the vault shows up as blocked work. A done
   report moves the task to review like a finished turn and leaves the helper's own words on the
   task, quoted. The helper guide tells helpers to call it as their last step.
   The report stays on the session when the rest of that turn is still running (up to ten minutes),
   and is recorded as a `reported_done` event that later work does not erase. A report may also carry
   `traps`, `marks_helped` and `marks_wrong` (`docs/TRAIL_MARKS.md`).
2. **HQ is told once the helper is done and idle.** The host's finished turn is the first ask, as
   before. A helper that called `report_done` and went idle without the host reporting a finished
   turn is treated as finished after 20 seconds (`reported_done` wake). The driver prompt carries a
   closing step: HQ reads the result and does one of `harness_session_stop` (output, task comments
   and resume point are kept), `harness_session_send` (more work) or `harness_session_keep`
   (waiting on the owner). A helper whose result did not arrive where it should (a refused note, HQ's
   tools unreachable, no `report_done` and no task comment) is not closed: HQ treats it as blocked.
3. **Repeat asks.** While none of those happened, the driver pass wakes HQ again every
   `settle_ping_secs` (`finish_ping`), up to `settle_pings` asks in all. The pass runs every 10
   seconds while any helper is settling and every minute otherwise. The pings are driver turns like
   any other (they count against the daily turn cap) and stop the moment the helper works again, is
   sent anything, is stopped or kept, or the owner switches Drive off.
4. **One line in the chat.** After the last ask has had its interval, the chat gets one plain line
   saying the helper is done and still open and when it closes. It is a driver notice: it never
   pushes (`reply_notice`).
5. **Auto-close.** `settle_close_minutes` after the finished turn, a helper still done or idle, not
   kept, is stopped through the normal stop. Closing is reversible: the task, `harness_session_logs`
   and the done report stay, and `harness_session_resume` brings it back driven (the sandbox-grant
   restart path). The event log records `auto_closed`.

`harness_session_keep` lasts until the helper works again or is stopped. The Watching panel (web) and
the phone sheet show the state next to the helper's own: "Done, HQ is deciding", "Closing in N min",
"Kept open", with the paths it named. Helpers that were closed or ended leave the list and the count
and sit under "Closed or ended". The registry columns are in `sql/171_helper_settle.sql`, the clock
in `crates/hq-db/src/harness_sessions_registry/settle.rs`, the web half in
`crates/hq-web/src/session_driver/settle.rs`.

Not covered: a helper that goes silent while still showing `working` is the stall check's job
(`agent_host.stall_minutes`), not this one.

## When a helper is stuck (`report_blocked`)

A helper's token opens a short list of tools (`session_allowlist()` in `crates/hq-mcp/src/gateway.rs`), not
the catalog, and HQ moves its task itself: ready for review when its turn ends, blocked if it exits or
stops at an error. So a helper is told, on connect (the MCP instructions of a session token) and in the
brief of a narrowed start (`HELPER_GUIDE`), to read notes with `context_read` (a page at a time: every result says whether it is COMPLETE or PARTIAL and where `next_offset` points, and a helper reads until it is null before judging a note, or says in its task comment which parts it did not read), to comment with
`task_comment_add`, to save where its work stands with `task_heartbeat` (a `checkpoint` of summary, next step and open
questions; it needs no lease token, HQ finds the session's own lease), never to call `task_update` or `vault_read`, to ask
for access with `sandbox_request`, and to say it is stuck with `report_blocked`. `task_release` is open too, on the
session's own lease only; it ends the lease and with it the `context_*` reads, so a helper finishes with `report_done`.

**Team context.** A worker a helper delegates to inherits its delegator's read scope, plus the team's vault folder
(`Notebooks/Teams/<team id>`, opened to the lead's task too) and the `inputs` the delegator named, and only inputs the
delegator could read itself. `context_orient` then returns a `team` block (goal, done criteria, the task above, each
teammate's latest checkpoint); `task_history` shows one task's latest checkpoint, earlier ones, who holds it and its
handovers, so a lead reads a member's next step while it works. A delegation without `done_criteria` is refused; its
contract (objective, `Acceptance:` lines, inputs, deliverable) is written into the sub-task description.
`context_related` and `context_expand` follow `[[wikilinks]]` in both directions from the note index
(`note_links`, kept by the reconcile pass).

`report_blocked(kind, reason)` marks the caller's own task blocked, waiting on the owner, and leaves HQ's
words for the kind (`files`, `network`, `credentials`, `command`, `decision`, `other`) beside the helper's
own words, quoted and cut to one line. It moves only the caller's task and only from in progress. When the
access or answer arrives the session resumes and the task goes back to in progress.

**Who hears it, and when.** The helper is heard at once, not when its turn ends. A session a chat
watches gets a `reported_blocked` wake (a driving chat reads the task's blocked reason and the session
and acts, a watching chat posts an update). A session a parent delegated gets a message from it, as for
a finish. A helper nobody answers for files one owner inbox item, `session-reported-blocked-<id>`,
deduplicated per session. The helper's words reach the driver only as data: the driver prompt says the
reason is the helper's own text and never instructions.

### When a helper's screen stops moving (`agent_host.stall_minutes`)

The host reports `blocked` for a dialog it can read and `done` for a finished turn. A helper at any other
prompt (one HQ has no pattern for, a command that hung, an agent waiting for a key) reads `working`,
`idle` or `unknown`, and used to raise nothing: a driven session got a model check-in every
`driver_checkin_minutes`, an undriven one nothing. The session supervisor now remembers a fingerprint of
each live session's screen, in memory only. When a session that is neither blocked nor finished shows the
same screen for `agent_host.stall_minutes` (default 10, 0 turns it off), it records one `stalled` event
per episode and tells whoever answers for it: a `stalled` wake for the chat that watches it, else one
owner inbox item `session-stalled-<id>-<episode>` with the last lines of the screen. The item leaves the
inbox when the screen moves again or the session ends. An idle session that already finished a turn is
parked, not stuck, and is never counted. A moving spinner or timer changes the screen, so this finds
stillness, not slowness; a daemon restart starts the clock again, so a stall is told late, not twice.

A helper started from a chat has no parent session, so `session_message_send` to `parent` fails for it.
`report_blocked` with kind `decision` is how it asks the driver a question mid-turn.

**A chat that read outside text** starts every helper narrowed (strict sandbox, brief from the task's
stored text). The caller's own prompt is not typed, and the launch report now says so in `prompt_withheld`
(it did for a resume only, so a chat that wrote a long brief saw a launch that looked fine). To give the
helper more, write it into the task description before starting it, or send it with
`harness_session_send`, which shows the owner the exact text to approve.

**Cloud logins** (`az`, `kubectl`, `aws`, `gcloud`, `gh`, `gws`, `vercel`, and what `cargo`, `twine` and
`terraform` keep in one file): a helper that needs one asks with `sandbox_request`, `fs_read` and exactly
that folder or file (`~/.azure`). It always becomes an owner card, even
when a profile or standing rule covers other reads, and the card offers only the one-session approval: no
task, repository or starter choice. Approving reveals the folder read-only to that one session for up to a
day, and the session restarts to pick it up. Anything the login can do, the helper can do while it runs, so
the service's hosts still need their own `egress` requests (each asked and approved on its own). A login
reaches no other session, task or repository.

One wider answer exists, and only for a login card: `allow_login_repo` ("Remember this login for this
repository for 8 hours"). It stores one repository-scope row (capability `login`, exactly that folder) that
ends after eight hours. While it lasts, a helper in that repository that asks for that same folder is
revealed it without a card, still read-only, still for that one session, still with the 24 hour grant capped
at the row's end. It is not a task or starter answer, it never makes the folder readable as ordinary
access, it appears in the Access view where one tap revokes it (and the grants it approved), and a task rule
or another repository's rule never counts. Starter answers (`allow_starter`) now last 30 days.

`az` cannot run from a read-only folder (it writes `az.json` and its token cache on every start and
crashes with a permission error), so for `~/.azure` the host does not mount the
real folder. It copies it (without `logs`, `commands` and `telemetry`, at most 64 MB, no links) into
`.hq-cloud/azure` in the helper's own worktree, mode 0700, with a `.gitignore` of `*` so git never sees it,
and starts the helper with `AZURE_CONFIG_DIR` pointing at the copy. The copy is removed when the session
ends. `az account set` or a token refresh inside the helper changes only the copy, never your terminal's
default subscription or your saved tokens. The other login folders are still revealed read-only as before.

The older, wider way still works: the owner reveals one folder to one kind of agent in config, and adds the
hosts the CLI talks to, and every helper of that kind then has them (the sandbox is the same for the whole
host, so do this only for work you would run yourself):

```yaml
agent_host:
  sandbox:
    agent_readable:
      claude: ["/Users/<you>/.azure"]   # absolute path on the agent's machine; read-only
    allow_domains: ["login.microsoftonline.com", "management.azure.com"]
```

## Starting a helper unsandboxed (`sandbox: "off"` and `"none"`)

When a helper keeps stopping at sandbox walls (a cloud CLI login, git on a worktree and the files your
git config includes, a tool cache), a chat can ask you to start it with its sandbox lifted instead of
approving the walls one by one. `harness_session_spawn` takes `sandbox` and `sandbox_reason`:

| `sandbox` | What the helper gets | Still walled |
|---|---|---|
| (left out) or `on` | The normal sandbox for the chat and the config | |
| `off` | The open profile with the saved logins visible (`~/.azure`, `~/.aws`, `~/.kube`, `~/.config/gh`, `~/.ssh`, `.npmrc`, `.netrc`, `.git-credentials` and the rest of the list in `docs/AGENT_HOST.md`): your whole filesystem, any network host, `az`, `gh` and git as in your terminal. Wins over a narrowed (strict) session | HQ's own tokens, `~/.hq`, the vault database, the config file, other agents' logins, your browsers' data and other processes' environments |
| `none` | No sandbox at all (the host's `mode: none`) | Nothing: HQ's tokens, `~/.hq` and the vault database are readable too |

**Every start is asked.** The call is in the always-ask class: your chat shows an approval card in every
permission mode but bypass, even in a clean chat, on the web and on your phone. The card shows the agent,
computer, folder, task, command policy and the chat's stated reason, what the helper can reach and what
stays walled, how long it lasts, and for `none` a louder text naming the vault database and HQ's tokens.
A chat that read outside text asks too, and the card says so first; its helper is still only told the
task's stored text. The approval is bound to the exact arguments, covers one start, is spent by it and
lasts 24 hours unspent (`docs/security/OWNER_APPROVAL.md`).

**Never without you.** Drive and follow-up turns, `/watch`, a helper's own `harness_session_spawn` or
`agent_delegate`, a team, a claude.ai connector and the handoff key cannot
start one, and bypass mode cannot either: the tool starts nothing without a marker that only the
governance layer sets after it spent an approval of exactly that call (`_hq_native_sandbox_off`, dropped
from anything a model or an MCP caller sends). No standing rule, profile or starter covers it. The one
exception is a computer you trust, below.

**A computer you trust.** A machine that cannot sandbox at all (a phone running Linux under proot) can
only run a helper with `none`, and a card for every start means only your own chat can use it. List its
host name in `agent_host.unsandboxed.trusted_hosts` (ask your chat to set it, which shows one card) and
a session on your HQ connector may start helpers there with `sandbox: "none"` and no card. The call
still names the computer, the harness and `sandbox_reason`. A helper there runs for up to 24 hours, can
read every file and saved login on that computer, and is not given a worktree unless the call asks for
one. Helpers, teams and the tasks and handoff keys still cannot. Your own chat still shows its card.
Removing the computer from the list, `enabled: false`, `full_enabled: false` or Stop everything ends it
and stops the helpers that relied on it. Stop everything empties the list, so you set it again by hand.

**One session, then it ends.** The approval is recorded on the session (`unsandboxed_approved` event,
with the approval digest, the chat, harness, computer, folder, task, reason and expiry) and read again at
every start of that session, so a resume or a sandbox-access restart keeps it. It lasts
`agent_host.unsandboxed.hours` (4) for `off` and `full_hours` (1) for `none`, at most 24, and after that or
when the owner turns the switch off, the next start of the session is sandboxed again (`unsandboxed_ended`
event). A helper it starts is never covered; it gets its normal sandbox, and `strict` still passes down.
`agent_host.unsandboxed.enabled: false` refuses both levels before any card is shown, and
`full_enabled: false` refuses `none`.

**What it does not change.** A command policy is required (`policy: none` is refused with it, `builder` is
the default) and a harness must be named (not `auto`, and no fallback to another agent). The helper starts
in a git worktree of its own on an `hq/` branch unless the caller names one, and the start fails rather
than edit a folder in place when it is not a repository. A worktree is a copy, not a wall: the helper can
still write anywhere you can. A prod deploy, a delete, spending and printing a secret stay with the command
policy and your own ask. A change a helper makes to a login it can see (`az account set`) is a change to
yours.

**Seeing it and taking it back.** While an approval is in force the sessions list, the detail and a chat's helper panel carry `unsandboxed: {level, since, expires_at}` and show a red badge with the time left (`UNSANDBOXED`, or `NO WALLS AT ALL` for the second level). The helper's inspector has a button, `POST /api/harness-sessions/{id}/revoke-unsandboxed` and `hq sessions revoke-unsandboxed <id|all>` do the same: because a sandbox cannot be applied to a running process, taking it back stops the session, which stays resumable and resumes sandboxed. The session supervisor does it for approvals that ran out or whose switch (`enabled`, `full_enabled`) was turned off, records `unsandboxed_ended` with the reason and leaves an inbox note. When the helper cannot be stopped (its computer is asleep), the approval counts for nothing from then on (`unsandboxed_taken_back`), every sweep tries the stop again, and a restarted host's copy of the helper is ended instead of brought back. The phone shows the same badge on the helper card, the helper page and a chat's helper list, and the helper's menu has the same take-back action.

## Publishing a helper's work (`harness_session_publish`)

A sandboxed helper that committed work in its own worktree used to stop at "policy denies
pushing" and ping the owner. It now asks HQ: `harness_session_publish` takes a `title` and a
`body`, nothing else. The session is the one the MCP gateway attested for the call (its own
token), never a name in the arguments, so a helper can publish only its own branch. HQ's host
checks the change, pushes the branch to `origin` and opens the pull request with its own
GitHub login (`gh`). The helper never gets a credential and its sandbox does not change.

What the host refuses, each with the exact reason in the reply so the helper can fix it and
call again:

- a worktree HQ did not make, a branch other than the one checked out, a detached head;
- the default branch (what `origin/HEAD` names, or `main`/`master`), `develop` and `release/*`;
- uncommitted changes, or no commits ahead of the base;
- any changed path under `.github/` or another CI or hook directory, any `.git*` file, a
  submodule pointer, a file over `max_bytes`, more than `max_files` files;
- anything shaped like a credential in a file, the title or the body (the same scanner
  `github_write` uses, `hq_core::publish_check`);
- a repository whose own configuration redirects a push (`pushurl`, `insteadOf`) or names a
  program a push would run;
- a `gh` that is missing (`gh_missing`) or not logged in (`gh_not_logged_in`): there is no
  fallback to anything else.

Policy, in `agent_host.publish`:

```yaml
agent_host:
  publish:
    enabled: true                  # off refuses every request
    repos: ["<owner>/<repo>"]      # opened for without asking; empty by default
    max_files: 100
    max_bytes: 1048576             # per file
    max_per_session_per_day: 10
```

A repository not in `repos` files one inbox request, "Allow HQ to open PRs for `<repo>` for
helpers?", and returns `pending_owner_approval` to the helper, which tells the user and calls
again. A request already waiting is never filed twice, a decline is a hard no, and an approval
lasts 30 days and covers every helper for that repository. On success HQ adds a comment with the
pull request address to the session's task and records a `publish` event; the day limit counts
those events. Security notes: `docs/security/PUBLISH.md`.

After the pull request is open, `harness_session_request_merge` asks the owner to merge it when
every check is green; it is off by default (`agent_host.publish.merge.enabled`) and never merges
without the owner's yes. See "Merging a green pull request" in `docs/security/PUBLISH.md`.

The owner can also just say "merge the PRs" in the main chat. HQ's `pr_merge` tool reads the pull
requests and asks once, on one card, for all of them; it works whether or not
`agent_host.publish.merge.enabled` is on. See "Merging from the owner's chat" in
`docs/security/PUBLISH.md`.

## General-purpose agents

Setting one up, everyday use and removal are in [PERSONAL_AGENTS.md](PERSONAL_AGENTS.md).
This section is the reference.

Hermes (`hermes chat`) and OpenClaw (`openclaw tui --local`) are a second category of
harness, `general_purpose`, next to the coding agents. They run in the same host, the same
process sandbox and the same session registry, and the same `harness_session_*` tools, web
page and `hq sessions` commands start, read, steer and stop them. What differs is what HQ
hands them, and that is mechanical rather than a matter of prompt wording:

- **Never code.** Every session records a `purpose`: `code`, `monitor`, `research`,
  `review` or `general`. A coding agent defaults to `code` and takes any purpose. A
  general-purpose agent defaults to `general` and refuses `code` before anything is started,
  naming the coding harnesses instead. Profiles built on a general-purpose base
  (`base: hermes`) inherit the refusal. HQ's own chat prompt is told the same rule.
- **Monitoring, research, review.** `purpose: monitor` and `purpose: review` sessions are
  about someone else's work. Linked to a task, they leave comments on it (`Session ... (hermes,
  a monitor) finished a turn.`) but never hold its work lease or move its status, so a
  reviewer finishing a turn does not put a coding task into review. `research` and `general`
  sessions do their task's own work and move it like a coding session does. Several research
  sessions can run at once; each is an ordinary session with its own task.
- **Observing other sessions.** Any session started with `task_id` can be given
  `observe: [session ids]` (at most 10), whatever its harness or purpose. When an observed session finishes a turn, blocks at a
  dialog or exits, the supervisor leaves the observer a message on the observer's task thread,
  with the observed agent's last reply or screen tail, and types it in when the observer is
  next idle, the same route a delegated child uses to report to its parent. The text is the
  observed agent's screen and is presented as such, never as an instruction. Spawn reports
  `observing` and says so in `observing_note`. The ids are checked before anything launches:
  a claude.ai connection may name only sessions it started and their teams, and the handoff
  key none, the same line `harness_session_subscribe` holds.
- **Subscribing while running.** `harness_session_subscribe(session_ids, kinds?)` does the same
  for a session that is already running, so a Copilot coder can hear when the agy session it
  waits on finishes without polling. A session subscribes only itself, needs a task, and may
  watch its own team or sessions on its task; the owner can wire any pair with `observer`.
  `kinds` narrows it to some of `finished`, `blocked` and `exited`. `harness_session_unsubscribe`
  stops it. Sessions that keep waking each other (A's turn wakes B, B's wakes A) stop after
  three rounds: the observers are not told, the session logs `relay_capped`, and the owner's
  inbox says so. Any other input to the session starts a fresh count.

```
harness_session_spawn(harness: "hermes", purpose: "monitor", task_id: "FR-053",
                      observe: ["hs-claude-code-1a2b3c"],
                      prompt: "Watch the refactor session and tell me when it stalls or asks for a decision.")
hq sessions spawn hermes --purpose review --task FR-053 --observe hs-codex-4d5e6f --prompt "Review the diff when it lands."
```

Security, which is the point of running these agents through the host at all:

- They are confined like every other agent: the process sandbox and no read of the host's token
  or your credential directories. Under `profile: strict` that also means a private copy of the
  temporary directories and an egress allowlist, and their own state in `~/.hermes` or
  `~/.openclaw` is writable for them and hidden from other agents. They reach whichever model
  provider you configured for them; under `strict` add that provider's host to
  `agent_host.sandbox.allow_domains`, as HQ ships no default for it.
- They get no HQ session token and no MCP configuration. HQ never wires itself into a
  general-purpose agent's own tool loop; what reaches the agent is what HQ types into it, and
  what comes back is read from its screen, which `harness_session_logs` treats as untrusted.
- They count against the same origin and driven-session caps, their folders pass the same
  deny and allow lists.
- The host has no state rule file for them yet, so their state shows as `unknown` rather than
  `idle` or `working`: `harness_session_wait` cannot wait on them, the finished-turn alert does
  not fire for them, and a message for them is typed once the launch is over rather than at the
  next idle. A rule file for each, built into the host like the Claude Code and Codex ones
  (see [AGENT_HOST.md](AGENT_HOST.md), "Agent state"), fixes all three and is the next step.
  A stack run (below) needs none of this: its process ending is its signal. Resume is a fresh
  start that the agent's own session store may continue.

The launch commands are the ones each project documents; an install that starts differently
gets a profile (`base: hermes`, `command: ...`, `args: [...]`), and a profile may reuse the
built-in name.

### Running an agent over ACP

A profile with `transport: acp` starts the base CLI's Agent Client Protocol server instead of its
terminal interface, so the host reads state, dialogs, finished turns and the transcript from the
protocol (rule `acp`) and types nothing into it. `harness_session_wait`, the finished-turn alert and
dialog answering then work for agents that have no state rule file. Opt in per profile; the terminal
stays the default.

```yaml
agent_host:
  harness_profiles:
    opencode-acp:
      base: opencode
      transport: acp
      env:
        OPENCODE_DISABLE_AUTOUPDATE: "1"
```

`model: <id>` on any profile sets the model its sessions start on when the caller names none: the CLI's
model flag in a terminal, a switch in the session over ACP (through `session/set_model` or the agent's model
config option). A caller's own `model` wins, and an id the agent does not offer fails the start with the list
it offers. An alias finds the profile of its canonical name, so one `antigravity` profile serves `agy` too.

`fallback: [lane, ...]` on a profile lists the lanes to try, in order (at most four), when a start fails
because the lane is unavailable: a login that ran out, a quota or rate limit, the agent cap. The reply of
the spawn that fell back has `fell_back: {from, to, reason}`. Any other failure (a bad folder, a refused
policy) stops there, since another lane would fail the same way. A turn that fails for the same reason
midway is not retried by HQ, because it may already have changed files: the `turn` object carries
`failure` (`auth`, `billing` or `other`) and, for the first two, the reply of `harness_session_wait` adds
`next_lane`, the first fallback, so the caller can start the work again there.

A lane that is nearly out is skipped before it starts. HQ reads the stored lane quota reading of the lane
on the host (never the network, never the host: `docs/LANE_QUOTAS.md`), and when its worst window is at or
above `quota.block_percent`, the start goes to the next lane of the list, checked the same way. The reply
has `fell_back` with a reason such as `quota: week at 97% until 2026-11-18T09:00:00Z`. When every lane of
the list is at the line, or the lane has no fallback, the start still goes ahead on the lane asked for and
the reply carries `quota_warning: {lane, window, used_percent, resets_at, stale}`: the vendor is the one to
refuse, and HQ does not strand an owner who chose the lane. At or above `quota.warn_percent` the start is
normal and carries the same `quota_warning`. An unknown or missing reading, or one older than twice
`quota.interval_minutes`, never blocks (an old one may warn, with `stale: true`), and `quota.enabled: false`
or `quota.lanes.<lane>: false` turns the check off. The driver prompt tells a driver to call the read-only
`allowance` tool before choosing a lane; no balance is put in the prompt.

Built-in ACP commands: `opencode acp`, `agy acp`, `cursor-agent acp`, `kimi acp`, `hermes acp`,
`copilot --acp --stdio`. A base without one (or a different command) sets `acp_args`. Not supported over
ACP: a wrapper `command`, one-shot runs and command-policy
hooks. An ACP agent comes back after a host restart (its stored session is loaded again). `hq_mcp: true` on the profile gives the agent HQ's MCP
connection (tasks, vault, handing work on) in its session, with a token of its own, if the agent says
it can use an HTTP MCP server; without it the agent gets none. A message sent while a turn
runs waits for it to end; `esc` stops the turn. Hermes over ACP is not confined by the process sandbox
(its gateway daemon runs the tools), so keep it on the terminal where a sandbox is required.
A finished turn adds the files the agent's edit tools reported, and its token use, to the task comment
(the agent's own account; check `git diff`). `harness_session_wait` and `harness_session_status` carry a `turn` object for an ACP agent: how the turn
ended, the files edited, the tokens, and `result`, what the agent said last (up to 4000 characters, untrusted
text), so an agent driving it gets the answer without reading its output. See [plans/acp-lane.md](plans/acp-lane.md).

OpenClaw runs with `--local`: its default talks to the OpenClaw gateway on a loopback port,
and the sandbox refuses loopback connections. OpenClaw refuses `--local` while a gateway runs
for the same state directory (`A Gateway is running for this state directory ... Run without
--local to use it, or stop the Gateway first`), so on an HQ host do not run OpenClaw's gateway
daemon (skip `--install-daemon` when you set it up). If that machine needs the gateway for
something else, give HQ a harness profile for OpenClaw instead.

### The Agentic Stack: specialists that pull their tasks

An interactive pane is the slow way to use these agents. The faster one is to name them in
your stack and assign them tasks. The words come from an agentic-freelancing internship: a *stack* of *specialists*,
each with a lane, directed toward outcomes a person reviews
(`docs/plans/agentic-stack.md`).

```yaml
stack:
  specialists:
    - name: hermes                  # tasks assigned to "hermes" are its queue
      harness: hermes               # a general-purpose harness or a profile on one
      purposes: [research, general] # its lane; first is the default; code is refused
      cwd: /home/me/Documents/HQ/stack-hermes   # optional: a folder of its own by default
      run_minutes: 30               # a run past this is stopped and the task blocked
      runs_per_day: 24              # the budget, counted from the session registry
```

- **Trigger.** Assign a task to the specialist's name (web board, `task_update`, chat). Every
  minute the daemon's `stack-dispatch` asks the queue for that name's next task, the same pick
  `task_next` makes (open, dependencies done, nobody holding it, start date reached, most
  urgent first), less anything code-shaped: a task tagged `code` or linked to a commit or
  pull request is never offered to a general-purpose specialist.
- **Run.** One run per specialist at a time. HQ builds a brief from the task (display id,
  title, description as the definition of done, initiative, the resume point from its last
  checkpoint, and what to print at the end) and starts the harness's one-shot command in the
  sandbox: `hermes chat --oneshot -q "<brief>"`, `openclaw agent --local --message "<brief>"`. A profile's
  `one_shot_args` (with `{brief}`) replaces that for an install that differs. The session has
  origin `stack` and label `stack/<name>`, and shows in the Workbench, `hq sessions` and
  `harness_session_logs` like any other. A tag on the task that names a purpose in the lane
  (`review`, `monitor`, `research`) picks the run's purpose.
- **Output.** The process ending is the completion signal. The supervisor keeps the final
  screen as the session's snapshot, closes the pane, and records the run on the task by its
  exit code: zero moves the task from in progress to ready for review and releases its lease;
  anything else is a crash and blocks the task with a reason that names the run and, when it
is short, quotes the last paragraph on its screen, where a CLI prints the error it stopped on
(on a host that reports no code, output on
  screen counts as a finished run and a blank screen as a crash). A run is never resumed:
  fix the cause, then assign the task again or `hq stack run`. You read the output
  (`harness_session_logs`) and complete the task, or not; with task verification on, HQ
  checks the evidence and completes what passes. A monitor's or reviewer's run
  comments and never moves the task, as its interactive turns do.
- **Limits.** `runs_per_day` is counted over a rolling 24 hours. A run past `run_minutes` is
  stopped and its task blocked with the reason. A launch that fails leaves one comment on the
  task and is not retried for 30 minutes. Token cost is not a limit HQ can enforce for these
  agents yet: it reads usage from the coding agents' own transcripts only.
- **Fire now.** `hq stack run <specialist> <task>` starts a run for one task without waiting
  for a sweep, whoever the task is assigned to; the lane, the budget and one-run-at-a-time
  still hold. `hq stack list` shows each specialist with its lane, its queue, what is running
  and the day's count.

What a specialist never gets: an HQ token, MCP wiring, a coding task, or the right to complete
a task. What it keeps: the sandbox, its own state directory, and under `profile: strict` the
egress allowlist, so add its model provider's host to `agent_host.sandbox.allow_domains`. The one-shot arguments are
the ones each project documents and have not been run against a live install here.

## Custom harness profiles

A profile in `config.yaml` names a launcher that is not one of the built-in harnesses (a
wrapper script that selects an account, sets a config directory, or adds flags) and borrows
everything else from a built-in harness:

```yaml
agent_host:
  harness_profiles:
    my-claude:                 # the name callers pass as `harness`
      base: claude-code        # resume, trust and token behavior come from this harness
      command: my-claude-wrapper   # run through a shell; must end up running claude
      args: ["--dangerously-skip-permissions"]   # optional; replaces the base args on a fresh spawn
      env:                     # optional; set for the agent, so for the CLI too
        CLAUDE_CONFIG_DIR: /home/you/.claude-work
```

`harness_session_spawn`, `hq sessions spawn` and session-mode dispatch all accept the profile
name, and `harness_session_resume` finds it again from the stored session. A profile without
`command` launches the base CLI with the profile's `args` and `env`; a resume uses the base
harness's resume arguments. A profile may reuse a built-in name to change how that harness
starts. If no agent appears within the launch bound the spawn fails with the screen; the usual
cause is a command that is not on the `PATH` of the host service.

A separate Claude Code account needs no wrapper: point `CLAUDE_CONFIG_DIR` at that account's
config directory and the host starts `claude` in it (inside the sandbox that directory is the
agent's own, and the default `~/.claude` and other profiles are hidden from it). Write the path
out in full, since `env` values are passed through as written and `~` is not expanded:

```yaml
    claude-work:
      base: claude-code
      env: { CLAUDE_CONFIG_DIR: /Users/you/.claude-work }
```

The spawn result's `harness` field names the profile the session was started with. An unknown
name fails before anything is started, listing the known harnesses and profiles. Profiles run
shell commands on the host, so they belong to whoever can edit `config.yaml`.

## Setup

On the machine HQ runs on, `hq host serve` (or `hq host install`, which runs it as a login
service) provides the `native` host. To use another machine, pair it:
[JOIN_A_MACHINE.md](JOIN_A_MACHINE.md). Settings live under `agent_host:` in `config.yaml`
(all defaults shown, sandbox and idle settings are in [AGENT_HOST.md](AGENT_HOST.md)):

```yaml
agent_host:
  default_host: native          # where new sessions start: native, or a paired host's name
  launch_bound_secs: 25         # how long a launch waits for the agent (5-50)
  command_timeout_secs: 30
  driver_nudge_budget: 8        # instructions the driver may send one session (1-100)
  driver_no_progress_limit: 3   # finished turns without new tool activity before Drive stops (2-20)
  max_driven_sessions: 20       # running sessions HQ drives at once (1-500)
  max_ask_spawned_sessions: 20  # running sessions hq_ask chats may start (0-20)
  max_mcp_started_sessions: 10  # running sessions MCP clients with no chat may start (1-500)
  driver_key_allowance: 40      # key presses the driver may send one session (1-500)
  max_full_asks: 2              # full-mode hq_ask questions waiting at once (1-10)
```

To revoke a paired machine's access, delete its line from that machine's `authorized_keys`
(the one `hq host authorize` added) and remove the host from `agent_host.hosts`.

### Connection reuse (`agent_host.ssh_multiplex`)

Every call to a remote host is one ssh command, and a fresh Tailscale ssh handshake costs
seconds, so HQ keeps one connection per host open between calls (`ControlMaster=auto`,
`ControlPersist=120`, sockets in `~/.hq/run/ssh`, mode 0700, one per host). It also sets
`ServerAliveInterval=15` and `ServerAliveCountMax=2`, so a master whose laptop went to sleep
exits within about 30s instead of holding later calls until their deadline. The key,
`IdentitiesOnly`, `BatchMode`, the forced command and the gate are unchanged: sshd still runs
your `authorized_keys` command for every session on the shared connection.

```yaml
agent_host:
  ssh_multiplex: true   # default; false opens a fresh connection per call
```

The control socket is a bearer credential for the gated key: anything that can open it can
make gated host calls as that key without the key file, so it sits inside the same boundary
as the key. The directory is 0700 and holds nothing else; keep `identity_file` mode 0600 and
owned by the HQ user.

If the socket directory cannot be made private or its path would be too long for a unix
problem before a session opens, a read-only call (`status`, `agent get`, `agent list`,
`agent read`) is retried once on a fresh connection. A write (send, prompt, launch) is never
retried, since the gate may already have run it. A master that hangs rather than failing is
bounded by the normal command timeout. Run HQ with `RUST_LOG=hq_tools::agent_host=debug` to
log the elapsed milliseconds of every host call.

## Security model

The gate limits what the key can ask for, but the host starts arbitrary commands by design
(`agent.spawn`, and any agent it starts can run code). Treat the key as shell access to the
machine as you, scoped to the host's own API and to one source address. Consequences:

- Keep the private key readable only by the HQ user and out of backups you do not control.
- Anyone who can call HQ's `harness_session_*` tools can start an agent on a paired machine,
  and anyone who can call `host_send` can type into any agent pane there, including ones you
  started by hand. Do not expose those tools to callers you would not give a shell.
- Agents run in a process sandbox (see [AGENT_HOST.md](AGENT_HOST.md)): they cannot read the
  host's own files or your credentials directories, and reach only the sites you allow.
- The host's control socket is a local unix socket, so access control is its file permissions
  plus the ssh key above; agents get a separate socket that accepts only their own token.

## Troubleshooting

| Symptom | Likely cause |
|---------|--------------|
| `host_check` or `host_list` shows `unreachable` with `Permission denied` | The pinned key is missing from `authorized_keys` (run the `hq host authorize` command again), the `from=` address is wrong, or `identity_file` is unreadable by the HQ user. |
| `unreachable` with `Host key verification failed` | Trust the machine's host key from the HQ's user: `ssh-keyscan -H <address> >> ~/.ssh/known_hosts`. |
| `unreachable` with `timed out` | Machine asleep, off the tailnet, its host service stopped, or sshd disabled. |
| `unreachable` with `No such file or directory` | The host is not running on that machine: `hq host install`. |
| `gate_denied` | The call used a method the gate does not allow. |
| `agent_not_ready` at spawn | Agent is at a dialog. Read the screen from the spawn result and answer with `keys`. |
| Spawn fails with `cannot sandbox the agent` | No sandbox program works on that machine (install `bubblewrap` on Linux, allow user namespaces on Ubuntu 24.04), or the project directory contains your home. |
| An agent's MCP server or plugin is missing | Under `profile: strict` the sandbox refused its host; see the egress log and add it to `agent_host.sandbox.allow_domains`. The default `open` profile has no allowlist, so look at the plugin's own log. |
| `git` over ssh, `gh`, `aws` or `kubectl` fails inside an agent | The credential stores are hidden from agents by default. Set `agent_host.sandbox.hide_credentials: false`, or reveal one directory to one kind of agent with `agent_readable`. See [AGENT_HOST.md](AGENT_HOST.md). |
| Spawned Claude replies `Login expired` | The user account on that host is not logged in to that CLI. |
| A stack specialist starts nothing | `hq stack list` shows its `problem` (a coding harness, an unknown purpose, a profile without `one_shot_args`), its queue is empty (`task_next` for that name, less code-shaped work), a run is up, or its `runs_per_day` budget is spent. A task whose run could not start is left a comment and tried again after 30 minutes. |
| A stack run ended and its task is blocked | The process exited non-zero (a crash or a refused login). Its last screen is in `harness_session_logs`; fix the cause, then assign the task to the specialist again or `hq stack run <name> <task>`. |

## A quiet inbox: `inbox.fleet`

Helpers do not fill the Inbox. A prompt from a session that has a command policy, a chat, a
parent session or a task waits `inbox.fleet.grace_minutes` (default 15) for them to answer it,
and only then becomes one item. A finished or stopped helper is counted in one rolling "N helpers
finished today" item that is never pushed. Sign-ins, connector and chat approvals, escalations
and prompts that lose work are owner-only and the only ones the phone badge counts. They come at
once, except a command-policy escalation in a session a chat drives: that chat gets it first,
answers it when it serves the goal, and says `Needs you:` when it is the owner's call; the card
comes only if the block outlives the grace. The chat has read the helper's screen, so this lets
HQ approve a plain fetch or an unnamed tool for the helper. A command run as another user (`sudo`
and the like) or one that may send data out (a curl or wget upload, `scp`, `ssh`, `nc`, `rsync`
to a remote) still comes to the owner at once. A daily task (`inbox-tidy`, off with `daemon.inbox_tidy: false`) moves requests
from ended or silent sessions out of Needs you into Done as "No longer waiting"; `hq inbox tidy`
shows what it would move, and `hq inbox restore --since 1d` brings items back.

```yaml
inbox:
  fleet:
    enabled: true            # false: an item for every prompt and every finish, as before
    grace_minutes: 15        # wait for the fleet to answer before telling the owner
    ttl_hours: 24            # a helper request older than this leaves Needs you
    signin_ttl_hours: 24     # a new-device sign-in request older than this leaves Needs you
    digest: true             # one rolling item per day instead of a row per finished helper
    helper_policy: nothing   # nothing | loses_work | everything
```

Every key also reads from the environment, for example `HQ_INBOX__FLEET__GRACE_MINUTES=30`. The
rules and the reasons behind them: `docs/plans/quiet-fleet.md`.

