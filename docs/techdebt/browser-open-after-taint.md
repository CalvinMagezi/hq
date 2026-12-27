# The browser tool's `close` is not gated after a tab was read

**Reason skipped:** the fix is an owner approval card for `close` in a tainted chat, and approval cards were outside HQ-BROWSER-002 (tabs and reading only).
**Date:** 2026-12-17
**Where:** `crates/hq-tools/src/browser.rs`, `crates/hq-agent/src/governance/tainted_calls.rs` (`browser_open_reason`)
**Remove when:** `close` asks the owner once the chat has read a page.

`open` is gated now: after outside text, an address the chat wrote asks the owner first when it is
long, may hold something private, or is on their own network (`browser_open_reason`). An address that
arrived from outside, or a bare path on a site the owner named, still opens without a card, local and
private network addresses included.

`close` can still end any tab the owner has open, the one they are working in included, with no
approval. The tool is withheld from helpers and unattended turns and is not in the MCP registry,
but the owner's own tainted chat can still call it.
