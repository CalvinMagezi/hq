# The browser tool's `open` is not gated after a tab was read

**Reason skipped:** the fix is an owner approval card for `open` in a tainted chat, and approval cards are outside HQ-BROWSER-002 (tabs and reading only).
**Date:** 2026-12-17
**Where:** `crates/hq-tools/src/browser.rs`, `crates/hq-agent/src/governance/owner_approval.rs`
**Remove when:** `open` (and every later acting call) asks the owner once the chat has read a page.

After `look` taints the chat, a page could steer the model into `open` on an address that carries
data out in its query string, through the owner's real browser. The tool is withheld from helpers
and unattended turns and is not in the MCP registry, but the owner's own tainted chat can still
call it.
