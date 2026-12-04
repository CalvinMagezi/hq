# Strict MCP isolation for Codex, Copilot and Cursor was never run on the real binaries

**Reason skipped:** only Claude Code was available where the isolation was written, so it is the one checked against a real binary (`crates/hq-host/tests/isolation_real_claude.rs`, opt in).
**Date:** 2026-12-04
**Where:** `crates/hq-host/src/isolation.rs`
**Remove when:** each of Codex (`-c mcp_servers={}` really empties a table the config file fills), Copilot (an empty or refused `mcp-config.json` is tolerated) and Cursor (same for `mcp.json`) has a run on the owner's machine that lists its tools under the strict profile and finds only `hq-session`.

If Codex merges `-c` tables instead of replacing them, the global servers stay and nothing says so. The first real strict Codex helper should have its tool list read before it is trusted. Antigravity, opencode, pi, kimi, qwen, hermes and openclaw have no isolation at all (`Level::None`): a narrowed start is refused for them and a strict one from `strict_paths` is not.
