# Agent routing defaults are a guess, and the team tree has no screen yet

**Reason skipped:** the built-in order in `agent_host.routing` could not be checked against how the owner's accounts and quotas really behave, and a tree view in the web and phone apps is a separate piece of interface work.
**Date:** 2026-12-03
**Where:** `crates/hq-core/src/config/agent_routing.rs`, `crates/hq-tools/src/harness_session/choose.rs`, `crates/hq-tools/src/a2a/tree.rs`
**Remove when:** the owner has run a week of real fan-outs with their own `routing` lists and the defaults match them (or are dropped for a required list), and the Helpers page shows `team_roster`'s `tree`.

- The default orders put Claude Code first for code and the lighter lanes (pi, Antigravity, opencode) first for reading work. That follows what the vault's wayfinder skill already said about research lanes, nothing measured.
- Auto choice only checks that a binary exists on a local host and that no quota or cap is hit. A remote host is trusted, and a lane that is installed but signed out is found when the start fails, then the next lane is tried (the existing fallback).
- A worker on Cursor, Antigravity or pi in a terminal gets no HQ session tools (`session-tools-cursor-agy-pi`), so it cannot call `team_roster` or `session_message_send`. HQ still passes its final reply to its parent, but its delegation prompt tells it to use tools it does not have. Auto choice does not yet prefer lanes that have them.
- The tree is returned by `team_roster` (tool and MCP). No page draws it yet.
- `agent_host.teams.harnesses` still defaults to empty, so a Claude lead's `auto` delegations stay on Claude until the owner lists the other agents there (they spend other accounts' credit).
