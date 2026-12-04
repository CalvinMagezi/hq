# The strict profile lets a helper read all of `~/.config`, `~/.local` and `~/.cache`

**Reason skipped:** found while closing the MCP exposure; fixing it means listing what each tool needs instead of the three folders, which is a design change of its own.
**Date:** 2026-12-04
**Where:** `crates/hq-host/src/sandbox.rs` (`HOME_READABLE`)
**Remove when:** the strict profile reads named subfolders of those directories instead of the whole of them.

A local MCP server's index (a code-memory database under `~/.cache` or `~/.local/share`) and other tools' settings are readable to a strict helper with a shell even when no MCP server is loaded, so keeping the servers out does not keep their data out. `~/.config/gh` and the other credential folders are already hidden by name.
