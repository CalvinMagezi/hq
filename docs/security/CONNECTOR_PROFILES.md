# Connector and key profiles: read, notes, full

A key or a connected client reaches HQ through one of three named profiles. Each is an exact list
of tools. A tool outside the list answers like a tool that does not exist, so a key cannot find
out what else HQ has by trying names.

| Profile | Environment key | Connector choice | Reaches |
|---|---|---|---|
| `read` | `AGENTHQ_SPARK_API_KEY` | Read only | Search and read the vault, session logs and events, memory graph. |
| `notes` | `AGENTHQ_NOTES_API_KEY` | Notes and tasks | `read`, plus adding and editing notes, plus the task tools. |
| `agent` | none (a principal key, `hq principal add --profile agent`) | Working helper | `notes`, less the chat-history tools, plus task history and activity, note provenance, task links and batch reads. Its writes into the People, Finances and Family folders are refused. |
| `full` | `AGENTHQ_API_KEY` | Everything | Every tool, with the connector's approval rules. |

The lists live in `crates/hq-mcp/src/gateway.rs`: `spark_readonly_allowlist()` (read),
`notes_allowlist()` (notes) and no list for full. `crates/hq-mcp/tests/scope_profiles.rs` runs each
profile against the real tools.

Two older keys sit beside these and are not profiles: `AGENTHQ_TASKS_API_KEY` (task tools only, no
vault) and `AGENTHQ_HANDOFF_API_KEY` (reads plus task writes plus starting coding sessions, which
is code execution on a host). They are unchanged.

## What `notes` holds

- Read: the same list as `read`.
- Note writes: `vault_note`, `vault_write_note`, `vault_append_note`, `vault_patch_section`,
  `vault_frontmatter_update`.
- Tasks: the same list as the tasks key (list, get, create, update, comment, claim, next,
  heartbeat, release, bulk create and update, links and time read, folders, initiatives, spaces).
  Task calls on this profile set no routing tags and write to no agent's mailbox.

Only `full` has: deleting, moving, importing or pinning notes; recording facts about a person;
review decisions (`note_review`); the identity note; deleting tasks and writing task links;
running shell commands, editing files, git and GitHub tools; `config_edit`; self-update; skills,
slash commands and agent definitions; starting, messaging or reading sessions beyond the read
list; `agent_delegate` and `session_message_send`; `hq_ask`; hosts and terminals; Google Workspace;
and everything that sends something to a person or an outside account.

## Folders a notes key cannot write

A write into a folder HQ loads as instructions or keeps private (`skills/`, `_skills/`,
`_commands/`, `agents/`, `_mailboxes/`, `_system/`, `_threads/`, `_data/`, `_trash/`) is refused
on an environment `notes` key, however the path is spelled. A connector grant of `notes` is held
to the same rule a `full` grant is: that write waits for the owner's approval and runs once, with
exactly the arguments the owner saw.

## Provenance

Task writes on a `notes` key or grant are attributed to `mcp:tasks` (the connector adds its
connection name). Note writes on an environment key carry no caller name, so they read as
`unknown` in a note's history; through a connector they carry `mcp:connector/<name>`. Review state
is not changed by either: a note written this way stays unreviewed until the owner decides.

## Moving an existing key or connection (migration)

Nothing changes until you choose it. Existing keys keep their lists, existing grants keep their
scope, `mcp_connector.default_scope` stays `read_only`, and the consent page now offers a
fourth and a fifth choice. The database migration `226_connector_notes_scope` only lets a grant be stored with the
scope `notes`: every existing grant and token is copied across as it was. `252_connector_agent_scope`
does the same for the `agent` choice, and keeps each grant's refresh key and counters.

To give a cloud session notes access:

1. **An environment key.** Make a new random value, put it in the server's key file as
   `AGENTHQ_NOTES_API_KEY=<value>` (on a server that is `/etc/hq/mcp.env`, the root-only file),
   restart HQ, and give the value to the client. A value that is also set as the spark or tasks key
   gets that narrower profile; a value shared with the full or handoff key gets `notes`, so never
   reuse one.
2. **The Claude connector.** In Settings, Claude connector, choose Allow a new connection, press
   Connect in Claude, and choose Notes and tasks on the consent page. To make it the preselected
   choice set `mcp_connector.default_scope: notes`. A connection already approved as Everything
   keeps that scope until it is disconnected and connected again: HQ never narrows or widens a
   grant in place.
3. **Switching the live connector** is the owner's step: connect the new one, check a read, a note
   write and a task in Claude, then disconnect the old Everything connection in Settings. Do not
   do this from a session that holds the key being replaced.

To go back, disconnect the connection or remove the key from the key file and restart; nothing else
needs undoing. The migration stays in the database: an older HQ build refuses to open a database
newer than itself, so rolling the app back past this change means restoring a backup taken before it.
