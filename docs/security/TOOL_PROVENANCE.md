# Which turn may change HQ itself

HQ has one chat mode. What a turn may do depends on who is behind it and what it has read, never
on a role and never on the words of a message.

## The table

`crates/hq-core/src/self_management.rs` lists every tool that changes HQ itself (the model, task
settings, a skill, a slash command, a watch, a computer, an update) and which kinds of turn do not
have it. The tool list of a chat turn, the web server's per-turn denials, the connector's ask turns
and the approval zones are read from it or checked against it by a test, so a new tool cannot be
added to one list and forgotten in another.

| Turn | Has the tools that change HQ |
|------|------------------------------|
| The owner's own typed turn (web chat, Telegram, Discord, CLI) | Yes, and each change waits for the owner's approval card for exactly that call |
| Automated: a driver turn, a follow-up, a watch | No. A call that reaches one anyway is refused with a reason |
| An outside question (`hq_ask`, the connector) | No |
| A helper HQ started | No |

Taint only tightens this: a chat that read outside text can still ask, and the card says so.

## Telling the model

A turn that lacks these tools gets one line in its per-turn note (not the cached system prompt)
naming what it does not have and why, so it can say what it wanted and the owner can ask for it in
the main chat. The line comes from the table and the kind of turn only, never from what the owner
has used.

## Token cost is not a filter

A message that reads as vault-shaped ships only the core tool schemas and defers the rest behind
`tool_search` (`SessionBuilder::slim_tools`). No tool is removed. The phone edition always does this.

## Delegation is guidance, not a lock

There is no orchestrator role. The chat has the file, git and shell tools like any other session,
and each call that changes things outside the vault and tasks waits for the owner's card. The
prompt tells the chat to hand sizeable code work to a helper with a task, a goal and done
criteria, and to keep small edits for itself; the owner's approval, not a removed tool, is what
stops a habit of editing files in chat. A helper HQ starts has no tool that changes HQ itself (see
the table above). `governance.orchestrator_role` no longer exists; a config.yaml that still has it loads and the key is ignored.

## GitHub reads

`github_read` and `github_clone` read GitHub without a shell. HQ builds each `gh`
  command line from validated parts, so a read cannot become a write. Without `gh` installed it reads
  public data over HTTPS. With neither `gh` nor `git` (a phone), `github_clone` downloads the default
  branch's tarball and unpacks only plain files and folders inside its top folder: links, devices and
  `.git` entries are skipped, and any path that would leave the checkout refuses the whole archive. The tool is only as strong as its argument checks: give `GH_TOKEN` a
  read-only, fine-grained token.

`github_read` and `github_clone` results count as untrusted input, like
  `web_fetch`. CI results of a repository the owner allows count as inside text, which lets HQ start a
  sandboxed helper on them without a card, unless a run was for a pull request from somebody else's
  fork (`from_fork`), whose job names and output that person wrote.

## Protecting identity and config

- Vault write tools refuse `_system`, `_threads` and `_data`, and the folders whose files
  become instructions (`skills`, `_skills`, `_commands`, `agents`, `_mailboxes`), however the
  path is spelled (`./_system/x`, `.//./skills/x`, `_System/x`). One parser,
  `hq_vault::rel_path::RelPath`, reads the path for the note tools, the move, trash and
  frontmatter tools (which also refuse `_trash`) and the connector gateway. Skills and slash
  commands change only through `skill_manage` and `slash_command_manage`. The vault read tools
  refuse `_data`, which holds keys and the database.
- `harness_session_spawn`, `work_intake` and `spawn_with` refuse a working directory that
  is the vault, HQ's config directory, a private vault folder, or a folder above the vault that is not
  a git checkout, on the host that holds the vault. A repo with its vault in `.vault/` can still be a
  session directory. Other hosts keep their own paths. Paths are compared as written, so a symlink into
  the vault is not caught.
- `convert_from_markdown`, `vault_export` and `vault_export_pdf` refuse an output path inside `~/.hq` or the vault's private folders.

## Settings and MCP servers from chat

`config_edit` changes a short list of settings (`KEYS` in `crates/hq-tools/src/config_edit.rs`),
and `remote_mcp_add` and `remote_mcp_remove` add and remove remote MCP servers. All three are in
the table, so only the owner's typed turn lists them, and each change waits for a card that says
what changes from and to (the old and new value, or the server's name and URL).

- **Only listed keys.** Nothing under `governance`, no token or key, no origin list, no connector
  setting, no skill setting and nothing that sends the owner's words to a model is in the list, and
  a test fails if one is added. Everything else is edited in the file by the owner.
- **Only the asked keys change.** The edit is line based, so comments stay. The new text is parsed
  and compared with the old one, loaded as the real config from a side file, and only then swapped
  in by rename. The old file stays as `config.yaml.bak-<time>` (five newest); if the new file does
  not load once it is in place, the backup goes back.
- **No key through a chat.** A server is added without a key, `live_user_turn_only: true`, and an
  https URL (http only for this machine) that carries no username, password or credential-looking
  query. A server that needs a key gets it from the owner, in the config file.
- **The secret.** A change runs only with the per-process secret in `hq_tools::owner_attestation`,
  which the approval layer sets after the owner approves that exact call. `model_switch` and
  `task_lifecycle_set` use the same one. A call with no model name or `action: get` asks nobody.
- **File tools.** `file_edit_batch` refuses the config file and its copies (`hq_core::config::
  protected::is_config_file`) and points at `config_edit`. A native chat session already refuses
  them through `always_denied_roots`.

## The full MCP key

A caller with the full MCP key (`AGENTHQ_API_KEY`) is the owner for every tool the gateway lists:
it can run `bash`, edit files and call `config_edit` with `get` (a `set` still needs an approved card), because nothing can tell it
from the owner. That is a decision, not a gap: guard the key like the owner's own login (a
root-only env file, never in a repository or a chat). The self-managing tools above are not
offered through the gateway, and the connector's confirm list (`connector_confirm_tools()`) still
asks for a click on the tools it names. The read-only key (`AGENTHQ_SPARK_API_KEY`) has none of
this.
