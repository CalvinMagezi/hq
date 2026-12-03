**Codex and Copilot helpers no longer stop at "Trust this folder?".** When HQ starts either one in a
worktree it made for a helper, it records that folder as trusted in the tool's own config
(`~/.codex/config.toml`, `~/.copilot/config.json`) first, the way it already does for Claude Code. It
only adds an entry, never changes one you set, and leaves a config file it cannot read alone.
