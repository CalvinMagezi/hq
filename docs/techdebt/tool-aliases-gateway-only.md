# Old tool names answer only through the MCP gateway

**Reason skipped:** The native chat session builds its tool list from the registry and the model only calls names it was shown, so resolving old names there would need a hook in the agent loop for a name no catalogue lists. The helpers and harnesses that still send an old name come in through the gateway.
**Date:** 2026-12-19
**Where:** `crates/hq-tool-api/src/aliases.rs`, `crates/hq-mcp/src/gateway.rs`
**Remove when:** One release after `session_message_send`, `work_intake`, `helper_handover`, `context_find` and `allowance` ship: delete the `ALIASES` and `RETIRED` tables and their gateway lines.

A chat turn that copies an old name from an earlier turn in the long chat gets an unknown-tool error and its did-you-mean line, not the new tool. Owner approval rules, parked calls and pending cards saved under an old name before the update are not rewritten either: a parked call is asked again, and a rule keyed on an old tool name (`approval_rules.tool`) stops matching. None of these hold a lasting grant for the renamed tools, which is why nothing migrates them.
