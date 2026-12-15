**Helpers stop stalling on routine access.** HQ now answers a helper's `sandbox_request` itself when it is
a package registry, a build cache, a scratch folder, a test port or a path in the helper's own project,
and none of the deny-list matches (secret files, git hooks, raw addresses, anything you list in
`agent_host.autonomy.deny_paths` or `deny_hosts`). Each grant is logged. The toolchain presets for a
project's own files (Rust, JavaScript, Flutter and Android, Python) are attached when a helper starts, its
`TMPDIR` is a folder inside its own worktree, and Codex no longer tries to nest its sandbox inside HQ's.
Anything the policy cannot judge still asks you. `agent_host.autonomy.enabled: false` restores the old way.
