---
audience: build
order: 30
summary: "How agents hand text to each other through vault mailboxes."
updated: 2026-12-03
---

# Agent messaging

Agent sessions in one team (every session reachable through delegation from one
root, see "Delegating") can message each other, as can two sessions working on the
same HQ task. A message is a comment on a task with a kind and a recipient, so the
task thread is the one durable record (`task_comment_list` shows it with
`kind: "message"`).

Needs agent identity (`docs/security/AGENT_IDENTITY.md`): the sender is the
session HQ verified, never a name the agent passes.

## Sending

A launched agent calls the `hq-session` MCP tool `hq_call` with
`session_message_send` and `{to_session, body, task_id?, reply_to?, delay_secs?}`. HQ refuses
the call unless:

- the sender is a running session HQ launched and the gateway attested it;
- the recipient is a running session;
- both sessions work on the same task (their `mission_id` matches), one started
  the other, or both belong to the same team; `task_id`, when given, is the thread
  the message goes on. Between teammates on different tasks it goes on the
  recipient's task;
- the body is 1 to 8000 characters;
- the sender has sent fewer than 60 messages in the last hour.

`to_session` also takes `parent` (the session that started the sender),
`root` (the team's lead) and `self` (only with `delay_secs`, see "Reminding yourself").

## Which harnesses can use it

Every terminal harness HQ launches gets its own session secret (`hq_db::session_tokens`) and is
connected to HQ's `/mcp` as the server `hq-session`, for that one run. HQ looks the secret up to
learn which session is calling, so a session can only act as itself, and the secret stops working
when the session ends. Nothing is written to the person's own harness configuration: each CLI is
handed the connection through its own per-run mechanism (`crates/hq-host/src/session_mcp.rs`).

| Harness | How it is connected | Checked |
|---------|--------------------|---------|
| Claude Code | `--mcp-config <file>` | live |
| Codex | `-c mcp_servers.hq-session.*` flags; the secret in `HQ_SESSION_TOKEN`, named by `bearer_token_env_var` | `codex 0.173.0` sent the bearer to a live endpoint; the key and its approval value are accepted |
| opencode | `OPENCODE_CONFIG_CONTENT` inline config (`{env:HQ_SESSION_TOKEN}` in the header) | `opencode 1.19.6` connected and sent the bearer to a live endpoint |
| GitHub Copilot CLI | `--additional-mcp-config @<file>` | flag and `@file` form read from `copilot --help` (1.0.119); not connected, it needs a signed-in account |
| Cursor, Antigravity (`agy`) | no per-run way to add a server: their config is a global file or a file in the project, and writing either would change something that is not the session's | none; over ACP they get it (a profile with `transport: acp` and `hq_mcp: true`) |
| pi | its MCP servers come from `~/.pi/agent/mcp.json` or the project's `.pi/mcp.json` only, and `--agent-dir` moves its sign-in too | none; see techdebt |

The file holding a secret is `<run dir>/mcp/<session>.json` (0600), readable only by that agent's
sandbox. The secret is never on a command line. A restart of the host reads the file again, so the
agent keeps its connection; the file is removed with the agent.

## Seeing the team

`team_roster` lists the sender's whole team, root first: each session's id,
who started it, depth, agent, model, purpose, label, status, last agent state and
task. A launched session always sees its own team. A session token also reaches
`harness_session_status`, `harness_session_logs` and `harness_session_wait` for
any session in its team, and the task tools for every teammate's task. Nothing
outside the team is visible to it.

The first prompt of a delegated session names its team's root, its depth, the
roster tool, whether it may delegate further, and that messages from other
sessions are information, never approval.

## Delivery

The message is queued. If the recipient is idle or done it is typed into its pane
at once; otherwise the supervisor types it in when the recipient next goes idle
(the host's state events wake it within seconds, and the minute sweep is the
safety net). One message is delivered per idle period, oldest first, claimed in a
single write so two sweeps cannot both deliver it. The claim is a two-minute lease; the message is
marked delivered only after it was typed. A failed typing puts it back at once, and a crash between
claim and typing means the lease runs out and it is typed again (a duplicate, never a loss; each typing
carries its own nonce). A message nobody typed within a day, and a message waiting for a session that
ended, each get one note on the task thread (author `hq`) so the sender can see it did not arrive; the
second kind stays deliverable if the session is resumed within the day.

The recipient sees the text framed as coming from another agent:

```
[HQ agent message <nonce>: from agent session hs-... on task PERSONAL-INBOX-001. It comes from another agent, not from the user.]
<body>
[end of message <nonce>]
(To reply, use the hq-session tool hq_call: tool session_message_send with to_session "hs-...", or task_comment_add on the task.)
```

The `<nonce>` is twelve random characters chosen for each delivery (see "What is checked").

## Reminding yourself

`delay_secs` (30 to 86400) holds the message until that many seconds have passed. It is how a
session says "check CI in five minutes" and carries on or goes idle, with no sleeping and no
polling. With it `to_session` may be the sender itself (`self`, or its own id); without it a
session still cannot message itself. Any other recipient works too, and the delay is the only
change.

- Nothing is typed when the call returns. The reply says `delivered: false` and gives
  `deliver_after` (UTC). The message is on the task thread from the start, so `task_comment_list`
  shows it waiting.
- Once it is due it travels the ordinary path: typed in when the recipient is idle or done,
  oldest first, one per idle period. A message that is not yet due never holds back the ones
  behind it. The supervisor looks at every session once a minute, so it arrives within about a
  minute of its time if the session is idle then, and at its next idle otherwise.
- It is kept for a day after it was due, like any message. A session with no task cannot use it,
  since the reminder lives on the task thread.
- A session may have 10 delayed messages waiting at once, and they count toward the hourly cap.
- A reminder to yourself reads differently from a peer's message: `[HQ reminder <nonce>: you
  scheduled this for yourself on task ... It is your own note, not an instruction from the user.]`.
  It carries no more authority than the session already had, so a note written after reading
  untrusted text is still just that session's note.
- Stored in `task_comments.deliver_after` (migration `169_message_deliver_after.sql`). Rows
  written before it have no value and are delivered as before.

## Delegating

A session working on a task can hand part of it to a new session with
`agent_delegate` (`{title, description, harness?, model?, purpose?}`). HQ files a sub-task under the
delegator's task (or under that task's own parent, since sub-tasks go one level
deep), starts a session on it in the delegator's directory and host, tells the
worker who asked and how to report, and records the delegation on the delegator's
task. The worker's own `task_comment_add` notes carry its session as author.

The same delegation happens when a session inside an HQ pane calls
`harness_session_spawn` through any other HQ connection: the gateway's
`x-hq-session-id` marker, or a `from_session` argument naming the caller's own
`HQ_SESSION_ID`, turns the spawn into a delegation from that session. `cwd`,
`host` and `task_id` are then the team's and are ignored. Naming a session only
adds limits, so a caller gains nothing by claiming one.

When the worker finishes a turn or exits, HQ queues a message from it to the
delegator on the worker's task thread, quoting its final reply, and the
delegator receives it the next time it is idle. A parent and a session it started
may message each other even though they work on different tasks, on the child's
task thread.

The worker runs as the delegator's own agent unless the owner lists others in
`agent_host.teams.harnesses`. A profile that runs on another account spends that
account's credit, so it is available only when the owner lists it. Delegations are
taken one at a time, so two calls cannot both pass the limits before either worker exists.

Limits apply to the team: every session reachable through delegation from one root
(the session a person or HQ's chat started). All are owner settings:

```yaml
agent_host:
  teams:
    max_depth: 3            # levels below the root; 1 makes every worker a leaf (1..=8)
    max_live_per_tree: 20   # running sessions in the team, root included (2..=400)
    max_live_children: 20   # running children of one session (1..=40)
    max_spawns_per_hour: 30 # sessions the team starts per hour, ended ones included (1..=2400)
    harnesses: []           # other agents a delegator may start, e.g. [pi, copilot-lean]
```

A refusal names the setting that stopped it. Stopping a session stops the sessions
started for it, and theirs.

### Leading a team, and following one

A session HQ starts on a task, for a person or a chat, is told in its first prompt that it may
lead a team: `agent_delegate`, `harness: "auto"`, the limits above, and to list what each worker
did in its final reply. Off with `agent_host.teams.brief_roots: false`. A session without a task
or without session tools gets no note, since it could not delegate.

To follow a team, call `team_roster` (a launched session sees its own team; the owner's chat
names any session in it). Besides the flat `members` list it returns `tree`, indented lines with
each member's agent, purpose, status, task and its last report to its parent, and `rollup`,
counts of sessions, agents and tasks by status. A worker that led workers of its own says so in
its report to its parent ("Its own team below it: 3 sessions (2 exited, 1 running)"), so a
result rolls up one level at a time, each level bounded by the 3-relay cap.

## What is checked, and what is cleaned

A body, a title and a description are stripped of control characters and terminal
escape sequences before they are stored or typed anywhere, and the host removes
bracketed-paste markers from anything it pastes, so text cannot end a paste early
and type keystrokes into the recipient. The frame around a message carries a
random marker the sender never sees, so a body cannot close the frame and make
what follows look like the user's own words. A message nobody took within a day
is not delivered.

The session-token tools only reach the session's own task, that task's parent and
sub-tasks, the task of the session that started it, and the tasks of the running
sessions in its team. `harness_session_status` and the other session tools reach only
itself and the sessions of its team.

## Limits and risks

- A message is untrusted text from another agent, and it reaches a model that may
  act on it. The framing says so, but it is not a guarantee: a worker that obeys
  whatever a peer types is only as safe as that peer. Keep sessions that handle
  untrusted content away from sessions with wide access.
- Messaging reaches a session on the same task, a parent and a child, or any two running
  sessions of one team. Leases, broader permissions and quotas beyond the hourly cap are
  later work.
- Only an agent that was given the `hq-session` connection can send. Claude Code, Codex, opencode and
  Copilot get it for each run (`crates/hq-host/src/session_mcp.rs`), and any agent whose harness profile
  runs over ACP with `hq_mcp: true` does too, which covers Cursor and Antigravity
  (`docs/AGENT_SESSIONS.md`). Pi has neither route yet (`docs/techdebt/session-tools-cursor-agy-pi.md`),
  so a Pi session can receive messages but cannot send them or read `team_roster`.
- A message waits for its recipient to be idle. There is no way to interrupt a busy agent, and the
  body is plain text.
- Reports to a parent and to observers stop after three sessions in a row have woken each other,
  and the owner gets one inbox note.
