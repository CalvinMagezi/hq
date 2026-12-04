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
| A guest or a restricted audience | No |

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
the table above). `governance.orchestrator_role` is read and ignored; it logs once when set.

## GitHub reads

`github_read` and `github_clone` read GitHub without a shell. HQ builds each `gh`
  command line from validated parts, so a read cannot become a write. Without `gh` installed it reads
  public data over HTTPS. With neither `gh` nor `git` (a phone), `github_clone` downloads the default
  branch's tarball and unpacks only plain files and folders inside its top folder: links, devices and
  `.git` entries are skipped, and any path that would leave the checkout refuses the whole archive. The tool is only as strong as its argument checks: give `GH_TOKEN` a
  read-only, fine-grained token.

`github_read` and `github_clone` results count as untrusted input, like
  `web_fetch`.

## Protecting identity and config

- Vault write tools refuse `_system`, `_threads` and `_data`, and the folders whose files
  become instructions (`skills`, `_skills`, `_commands`, `agents`, `_mailboxes`), however the
  path is spelled (`./_system/x`, `.//./skills/x`, `_System/x`). One parser,
  `hq_vault::rel_path::RelPath`, reads the path for the note tools, the move, trash and
  frontmatter tools (which also refuse `_trash`) and the connector gateway. Skills and slash
  commands change only through `skill_manage` and `slash_command_manage`. The vault read tools
  refuse `_data`, which holds keys and the database.
- `harness_session_spawn`, `harness_session_handoff` and `spawn_with` refuse a working directory that
  is the vault, HQ's config directory, a private vault folder, or a folder above the vault that is not
  a git checkout, on the host that holds the vault. A repo with its vault in `.vault/` can still be a
  session directory. Other hosts keep their own paths. Paths are compared as written, so a symlink into
  the vault is not caught.
- `convert_from_markdown`, `vault_export` and `vault_export_pdf` refuse an output path inside `~/.hq` or the vault's private folders.
