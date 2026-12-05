**Commands HQ runs on your computer find the tools you installed yourself.** A host started by the
system has a short PATH, so `claude`, `codex`, `bun` or `cargo` in your own folders were "not
installed" to it. The host now also searches `~/.local/bin`, `~/.bun/bin`, `~/.cargo/bin`,
`~/.npm-global/bin` and `~/bin`, after the system folders.
