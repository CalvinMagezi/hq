# Approval decisions and topic events carry no outside actor in the ledger

**Reason skipped:** neither has an outside actor to stamp today, so the stamp would always read `owner`, `job` or `hq`, which the tables already say.
**Date:** 2026-12-22
**Where:** `crates/hq-db/sql/173_topics.sql` (`topic_events.actor` CHECK `owner|job|hq`), `owner_approvals` (`crates/hq-db/sql/113_owner_approvals.sql`), `crates/hq-mcp/src/ledger.rs`
**Remove when:** an outside agent can create an approval card or move a topic (a connector grant that reaches `topic_manage`, or an approval raised from an MCP call), or the owner asks "who approved this for whom" and the inbox item is not enough.

LG1 in the brief said to stamp approvals and `topic_events` with the actor. Checked on 2026-12-22:
`topic_manage` is owner-only, and approval cards are raised by the owner's own chat, hosts and helpers,
never by an MCP caller. So there is no `_hq_actor` to carry. The outside call that led to an approval
is already a `write` row with its trace id, and the approval item itself is in the inbox.

What building it would take: a ledger kind `approval` (decision, tool name, the item id, the
requester's actor) written where an approval card is answered (several paths: chat card, `host_run`,
`pr_merge`, helper requests), and an `actor_id` column on `topic_events` (a table rebuild, because the
CHECK on `actor` has to widen). That is real work for a record that would only ever say `owner`, so it
waits for a real source of outside actors.
