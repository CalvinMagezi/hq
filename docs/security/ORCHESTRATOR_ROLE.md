# Orchestrator role

`governance.orchestrator_role: true` makes web chat plan, delegate, monitor and report instead of
doing development work itself. It is off by default. CLI, Telegram, Discord and MCP sessions keep
the Implementor role and are unchanged.

The limits are in code (tool catalog, sandbox, guardian), not in the prompt.

## What an orchestrator turn has

Everything an Implementor web-chat turn has, minus the tools that change files or git history: `edit_file`, `write_file`, `file_edit_batch`,
`rollback_file`, `git_commit`, `git_pr` and `github_write` (`ORCHESTRATOR_REMOVED_TOOLS` in
`crates/hq-agent/src/builder.rs`). Tools that change HQ itself are not removed by the role; see
`TOOL_PROVENANCE.md`.
It keeps reading and searching (`read_file`, `grep`, `find_files`, LSP, `git_log`, `git_diff`,
`git_status`), the vault, tasks, memory, web, `convert_*`, and every tool for starting and steering
coding sessions (`harness_session_*`, `host_*`, `spawn_subagents`).

- **Shell.** `bash` runs in a read-only sandbox: no network (on macOS also no local sockets and no
  `open`, `osascript`, `launchctl` or `defaults`), only scratch space writable. On Linux, local
  filesystem sockets that bubblewrap does not mask are still reachable. If the host
  has no sandbox backend (bubblewrap, `sandbox-exec`), `bash` is not offered at all.
- **Children.** `spawn_subagents` children inherit the role: they can read and report but have no
  file or git writers, and cannot be sent to a harness that edits files (such as `claude-code`). Drafts come back as text and the orchestrator saves them with
  `vault_write_note`.
- **GitHub.** `github_read` and `github_clone` read GitHub without a shell. HQ builds each `gh`
  command line from validated parts, so a read cannot become a write. Without `gh` installed it reads
  public data over HTTPS. With neither `gh` nor `git` (a phone), `github_clone` downloads the default
  branch's tarball and unpacks only plain files and folders inside its top folder: links, devices and
  `.git` entries are skipped, and any path that would leave the checkout refuses the whole archive. The tool is only as strong as its argument checks: give `GH_TOKEN` a
  read-only, fine-grained token.
- **Out of lane.** Calling a removed tool returns a short message that says to start a coding
  session with `harness_session_spawn` (task id, goal, done criteria), and records one denial through
  the usual denial notifier. A shell write that the sandbox blocks gets the same hint.

- **Exports.** `convert_from_markdown`, `vault_export` and `vault_export_pdf` may write only under the vault's `Notebooks/` folder or the
  temp directory (symlinks and `..` resolved).
- **Untrusted content.** `github_read` and `github_clone` results count as untrusted input, like
  `web_fetch`.

## Not covered

`self_update_*`, `skill_manage`, `slash_command_manage`, `watch_create`, `host_add`, `model_switch`
and `task_lifecycle_set` stay available, and each change waits for the owner's card (`TOOL_PROVENANCE.md`).

## Protecting identity and config for every role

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
