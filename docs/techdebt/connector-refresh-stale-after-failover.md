# A failover to a warm copy can leave a claude.ai connection with a refresh token the new hub never saw

**Reason skipped:** the connection fix (no time limits, 10 minute replay window) is a separate concern from how
a warm copy is taken, and the right cure needs a choice from the owner. Found while checking that grants move with
the hub (workstream CN1 of the 2026-12-21 multi-agent readiness brief).
**Date:** 2026-12-21
**Where:** `crates/hq-db/src/mcp_connector.rs` (`refresh`, `issue_tokens`), `crates/hq-cli/src/commands/bridge_warm.rs`
**Remove when:** a client that refreshed after the last warm copy still connects after a failover, with a test.

What holds today: the grants and their tokens are rows in `vault.db`, the warm copy is a whole encrypted backup
(`VACUUM INTO`, no table skipped), and the restore a takeover runs does not call `hq vault moved`, so grants survive
a move that goes through the copy. A planned move ("Move HQ to this phone") takes a last copy first, so nothing is
missed there.

What does not hold: refresh tokens rotate on every use (an access token lasts one hour). A client that refreshed
after the newest copy holds a refresh token the new hub has never seen, so its next refresh is refused and the client
asks the owner to connect again. A copy is at most 15 minutes old, so an unplanned failover (hub dies) catches about
one connection in four mid-rotation. A grant made inside that window is gone as well.

Ways out, none built:
- Longer access tokens (a day), so a rotation is rarer. Revoke still ends a grant at once, because revoking deletes
  its access tokens.
- Refresh tokens the hub can check without having stored them: `hqr_` + grant id + counter + an HMAC under a per grant
  secret that is in the copy. Any hub with the grant row accepts the next counter value. A bigger change to token storage.
- Take a copy right after a rotation (cheap when only the oauth tables changed).
