# The main chat's history is built twice, once for the web and once for the relays

**Reason skipped:** the web builder sits in `hq-web` beside its attachment parser, and moving it into `hq-agent` would have pulled the attachment format along in the same change as the relay append.
**Date:** 2026-12-02
**Where:** `crates/hq-web/src/ws/mod.rs` (`thread_history`), `crates/hq-relay/src/main_chat.rs` (`history`)
**Remove when:** one function in `hq_agent::fold` turns a `ThreadView` into history messages and both callers use it.

Both read the same view and the same taint rule (`fold::view_taint`). They differ only in wording:
the relay writes a short note for attached files and a fixed label for an MCP client's question,
where the web names the files and the client. A change to how history is shown to the model has to
be made in both places until they share one builder.

One other gap the relay append leaves: `/reset` and `/new` in the owner's own Telegram or Discord chat clear only that relay's own short
window. The relay now reads the main chat instead, so they no longer change what HQ sees there.
They retire in Phase 4 of `docs/plans/one-assistant.md`.
