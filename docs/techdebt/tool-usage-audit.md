# `hq audit` undercounts and can misread outcomes

**Reason skipped:** each needs its own change to a call path; the counts are still useful as a floor.
**Date:** 2026-12-22
**Where:** `crates/hq-agent/src/session/routing.rs`, `crates/hq-mcp/src/gateway.rs`, `crates/hq-db/src/tool_usage_audit.rs`
**Remove when:** every call path writes one row with its true outcome.
- No row is written for `tool_search`, `drop_tool_output`, unknown tools, a call stopped midway,
  `hq_discover`, `hq_presence`, a write tool refused by `hq_read`, or tools run directly by the CLI
  or the session driver.
- A native call that returns its refusal or timeout as text counts as a success.
- Child and edge coding sessions are not told apart from the chat that started them.
- Re-importing an old coding-agent transcript after rollup can count its model calls twice, and some
  legacy model calls are never recorded.
- `never_called` compares names verbatim, so retired aliases are not merged, and native-only tools
  are not in the catalogue it compares against.
- A shell-enabled session on the same machine can run `hq audit`, which puts its counts in a prompt.
- `tool_usage` is kept for ever unless `usage_ledger.tool_call_days` is set.
