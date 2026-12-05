# `/reset` and `/new` in the owner's Telegram or Discord chat no longer change what HQ sees

**Reason skipped:** the relay now reads the main chat instead of its own short window, and removing the two commands belongs to Phase 4 of `docs/plans/one-assistant.md`, not to the change that made the relay read the main chat.
**Date:** 2026-12-02
**Where:** `crates/hq-relay/src/main_chat.rs`, the relay chat commands in `crates/hq-relay/src/chat_commands.rs`
**Remove when:** Phase 4 of `docs/plans/one-assistant.md` retires `/reset` and `/new`.

`/reset` and `/new` in the owner's own chat clear only that relay's own short window. The relay reads the main chat, so they no longer change what HQ sees there.

The other half of this note, that the main chat's history was built twice (once for the web, once for the relays), is fixed: both use `hq_agent::fold::history_from`, and `crates/hq-agent/src/fold/history_golden.json` is the one chat all three paths are tested against.
