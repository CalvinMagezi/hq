# HQ registers itself at each MCP service, the way the standard is leaving behind

**Reason skipped:** the newer way (a Client ID Metadata Document) needs an https page that says who HQ is, and there is none that every HQ could share.
**Date:** 2026-12-24
**Where:** `crates/hq-tools-web/src/remote_mcp/sign_in.rs` (`client_for`)

MCP's authorization specification of 2026-07-28 marks dynamic client registration as deprecated and keeps
it for at least twelve months. A service that drops it, and offers only the document, can still be used
with a client ID the owner makes there.

The fix is one static JSON file on the project's own site, whose address HQ sends as its client ID when
the service says `client_id_metadata_document_supported`.
