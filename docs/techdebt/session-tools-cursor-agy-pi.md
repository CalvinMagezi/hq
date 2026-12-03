# Cursor, Antigravity and pi sessions in a terminal get no HQ session tools

**Reason skipped:** none of the three takes an MCP server for one run from outside. Wiring them would mean writing into the person's own harness configuration or into the project folder, which a launched session may not do.
**Date:** 2026-12-03
**Where:** `crates/hq-host/src/session_mcp.rs`, `crates/hq-tools/src/harness_session/launch.rs` (`wants_session_mcp`)
**Remove when:** one of them gains a per-run MCP flag or a config path variable that leaves the rest of its configuration and sign-in alone, or HQ decides to give them a shell tool for HQ's session calls.

What was found, read from each CLI's own documentation on 2026-12-03 and not run:

- Cursor (`cursor-agent`) reads `~/.cursor/mcp.json` and a project's `.cursor/mcp.json`, and asks to approve each server (`--approve-mcps` skips that). A project file would sit inside the worktree, where it can be committed.
- Antigravity (`agy`) reads `.agents/mcp_config.json` in the project and `~/.gemini/config/mcp_config.json`. No flag or variable moves either. Its header substitution is undocumented.
- pi reads `~/.pi/agent/mcp.json` and a trusted project's `.pi/mcp.json`. `--agent-dir` or `PI_CODING_AGENT_DIR` can point at another directory, but that directory also holds pi's settings and sign-in, so a per-session copy would have to mirror them.

All three still get HQ's tools over ACP where the CLI has an ACP server (`cursor-agent acp`, `agy acp`): a harness profile with `transport: acp` and `hq_mcp: true`. A pi session has no ACP server in HQ's table, so it has no route today.
