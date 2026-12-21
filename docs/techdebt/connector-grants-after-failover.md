# A failover to a warm copy forgets a connection made, or revoked, after the copy

**Reason skipped:** refresh tokens are now signed and checked from the grant row (`crates/hq-db/src/mcp_connector/signed.rs`),
so a connection that refreshed after the newest warm copy survives a failover. What a copy cannot carry is a change
the old hub made to the grant list itself.
**Date:** 2026-12-21
**Where:** `crates/hq-db/src/mcp_connector.rs`, `crates/hq-cli/src/commands/bridge_warm.rs`
**Remove when:** a grant made, and one revoked, in the last 15 minutes before an unplanned failover are both right on the new hub.

- A connection made after the newest copy is unknown to the new hub. Claude has to be connected again (one tap on the
  consent card).
- A grant revoked after the newest copy is live again on the new hub. A revoke before a failover is rare; the owner can
  revoke it again (`hq connector revoke`).
- Planned moves take a last copy first, so neither happens there.

Closing it means a small replicated log of grant changes, or a copy taken right after each connect or revoke.
