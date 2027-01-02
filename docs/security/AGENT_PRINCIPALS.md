# Agents with a key of their own

HQ is the one place the owner's work lives. Codex, Gemini and Claude are workers that connect to it.
Each outside agent can have its own key, called a principal, so HQ can say which agent made a call,
limit what it can use, pause it, and cut it off without touching the others.

This is the first slice of the multi-agent design (vault note `Multi-Agent Vault and Coordination
Design 2026-12-18`, workstream W1). It adds identity and profiles. Vault write locks, a typed message
envelope and cross-agent leases come in later slices.

## Use it

```
hq principal add codex-laptop --vendor openai --surface cli-local --profile notes
hq principal list
hq principal pause codex-laptop
hq principal resume codex-laptop
hq principal profile codex-laptop read
hq principal revoke codex-laptop
```

`add` prints the key once and a ready-made snippet for Codex, Gemini CLI and Claude Code. HQ keeps
only a hash, so a lost key means revoking the agent and adding it again. The agent sends the key as
`Authorization: Bearer <key>` to the same `/mcp` address the owner's keys use.

## Which route each agent takes

Two different keys exist and they do different jobs.

- **A session token** is minted by HQ for an agent HQ itself launches (Codex, Copilot, opencode, and
  Claude Code in a terminal; Antigravity and Cursor over ACP with `hq_mcp: true`). It lives as long as
  that session and is wired in for you (`docs/AGENT_MESSAGING.md`). Nothing to do.
- **An agent key** (this page) is for an agent you start yourself, on any machine, or a cloud chat:
  Gemini CLI, Codex run by hand, a Claude routine. You make the key and paste it once.

Gemini CLI, in `~/.gemini/settings.json` (the key stays in an environment variable):

```json
{ "mcpServers": { "hq": { "httpUrl": "https://<your HQ address>/mcp",
    "headers": { "Authorization": "Bearer $HQ_AGENT_KEY" } } } }
```

Antigravity takes the same `Authorization` header in its `mcp_config.json`. Use `read` unless the agent
has to write notes.

## What a profile allows

| profile | tools |
|---------|-------|
| `read` | the read list (`spark_readonly_allowlist()`): vault search and read, session reads |
| `notes` | read, plus adding and editing notes and working tasks (`notes_allowlist()`) |

A tool outside the profile answers exactly like one that does not exist. A `notes` agent cannot write
into HQ's own folders (skills, commands, agents, system): it has no owner standing behind it to
approve that, the same as a notes key. `worker`, `coordinator` and `full` are not offered to agents
yet; the owner's own sessions keep their existing keys.

## What is recorded

Every note and task write an agent makes is attributed to `mcp:connector/pr_<name>`, so
`note_provenance` and task history name the agent, not just "an MCP client". The gateway sets that
name from the key. An agent cannot send its own: `_hq_*` arguments from a caller are dropped.

Every call, on any key, also carries one actor id (`hq_db::actors`): `env:<scope>` for a key in HQ's
environment, `owner@<device>` for a paired device, `pr_<name>` for an agent's own key,
`grant:<id>` for a claude.ai connection and `helper:<session>` for a launched helper. The gateway
sets it from what the request proved, logs it as `agent_name` in `tool_usage` (it used to be
`mcp-external` for all of them) and passes it to tools as `_hq_actor`.

A call's `_meta` adds what the client says about itself, recorded and never trusted for authority:
`hq/agentSession` (a handle HQ issues in the reply's `_meta` when a call sends none; send it back to
stay one session, since the 2026-07-28 spec has no protocol sessions), `io.modelcontextprotocol/clientInfo`
(name and version) and a W3C `traceparent`. They reach tools as `_hq_agent_session`, `_hq_client` and
`_hq_trace_id`, and `tool_usage.session_id` holds the handle.

## What each agent did: the ledger

Every call that changes something, every task or note an agent opens, and every search it runs
(as a hash of the query and a count, never the words) adds one row to `hq_ledger`. A row names the
actor id above, the agent session and client when the call said them, a trace id and span id (the
caller's own from `traceparent`, else HQ's), the tool, the task or note, whether it worked, and the
argument names (never their values). The table refuses UPDATE and DELETE, so what an agent did stays
as it was recorded. Read it with the `trace` tool on the full key:

```
trace(client="gemini", since="1d")      what did Gemini touch yesterday
trace(task="WRK-12")                    who changed this task
trace(trace_id="0af7...")               everything one run did
trace(actor="pr_codex-laptop", kind="write", since="2h")
```

`task_update` also adds one `field_changed` row per field it moved (title, description, status,
priority, dates, estimate, blocked reason, waiting on, parent, tags, assignees) with the old and new
value, each cut to 300 characters. `task_history` shows the latest 20 under `changes`;
`trace(task="WRK-12", kind="field_changed")` shows all of them. `task_update_many` goes through the
same path. `task_shelve`, `task_unshelve`, `task_shelve_completed` and `task_bulk` (apply and undo)
add rows for the three marks a task can carry: `shelved`, `hold` and `archived`. A bulk plan's id is
the `batch_id` of every row it makes, and a `task_update_many` or `task_create_many` call over the
HTTP door gets one minted, so `trace(batch_id=...)` lists everything one bulk action did. Status moves
by claim, release and verify were already in `task_events`; changes made in the web app or the
phone's own screens are the owner's and are not in the ledger.

Notes keep their last versions. Every write of a note, by an agent or the owner, adds a row to
`note_versions` with the text, who wrote it (the same attribution as `note_provenance`) and the
trace id of the call; the text an agent is about to replace is kept first, so its change always has
a "before". At most 20 versions a note, none older than 90 days beyond the newest, 64 KB a version
and 50 MB in all. `note_history(path)` lists them with lines added and removed; `note_history(path,
version=<id or hash start>, text=true)` gives one version's diff and text. A deleted note keeps no
text. It is its own table, so it can never change what HQ trusts.

How long rows stay: a read (a task or note opened, a search) 90 days, everything else 365 days.
The daily vault cleanup first appends each closed month to `_data/ledger/ledger-YYYY-MM.jsonl`
(owner-only: folder mode 0700, file 0600, and `_data` is a private vault folder no vault tool
reads), then drops the rows past their age from the database. It prunes nothing that is not already
in the file, and a file that cannot be written stops the prune. The 90 and 365 day floors are also
in the database trigger, so a fault in the pruning code cannot remove a newer row.
`trace_export` (same filters as `trace`) writes a filtered copy to `_data/ledger/exports/` and
returns the path and a count.

`trace(actor=...)` or `trace(session=...)` also lists, under `notes`, the notes that actor or session
last wrote (path, time, review state, task), from note provenance, so "what did this agent do" and
"what did it write" are one question.

Not in it: approval decisions and topic events. They have no outside actor to record (topic changes
are owner-only and approval cards are raised by the owner's own chat and helpers), so a stamp would
only say `owner`. A call the
gateway never sees (a native chat turn) is not in it.
A tool that does not declare itself read-only is recorded as a write.

## Two agents, one note

`vault_read` returns `content_hash` for the whole note. `vault_write_note` and `vault_patch_section`
accept it back as `if_hash`. If the note changed in between, the write is refused, nothing is
touched, and the error names the current hash: read again, fold the change in, send the new hash.
`if_hash: "none"` means the note must not exist yet. Leave `if_hash` out and a write behaves as it
always did, so no existing caller changes. Appends do not check, since two appends cannot lose each
other's text.

## Pause and revoke

Stop everything (the button, or `hq stop-everything`) pauses every active agent key at once; each is
resumed by hand. A paused agent's calls fail with a plain message naming the agent and the command to resume it. A
revoked agent's key never works again. Neither touches any other key. Leases an agent holds expire
on their own time-to-live; releasing them at revoke time comes with the lease work.

A database restored from a backup or a live copy holds every key that was not revoked in it, since a
revoke made after the copy is not there (`hq_db::copy_hold`). A held key reads as paused and is
resumed the same way.

## Limits worth knowing

- The key is a bearer secret. Do not put it in a note, a chat, or a repository. Keys are hashed at
  rest and start with `hqp_`, so secret scanners can find a leaked one.
- Per-agent byte budgets, lanes and the review lane are later slices.
