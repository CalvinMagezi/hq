# HQ cannot be moved by asking in chat

**Reason skipped:** the design has a `hub_switch` chat tool. Today the phone that takes HQ needs the
seven backup words typed on it, so a chat request could only send that phone a notice telling the
owner to open Pair a device and do what the button there already does. It becomes worth building
when the words are kept on the standby (`takeover-words-not-kept.md`), because the request could then
finish the move by itself behind one card.
**Date:** 2026-12-22
**Where:** `crates/hq-cli/src/commands/bridge_handover.rs`, `bridge_watch.rs`
**Remove when:** a chat tool can ask a named standby to take HQ and the move completes without typing.
