# Desktop mods from chat: no queue when the Mac is off

**Reason skipped:** a queued write would have to keep the approved file somewhere until the Mac answers and bind the owner's yes to a later moment, which is a second approval path. The first slice answers "nothing was changed, ask again when it is on" instead.
**Date:** 2026-12-08
**Where:** `crates/hq-tools/src/desktop_mod.rs` (`host_error`)
**Remove when:** the owner has used `desktop_mod` for a week and asks for it, or a card tapped while the Mac is off is a regular annoyance.

- A `put` approved while the computer is off or asleep is spent: the owner approves again later.
- Nothing has run against a real Mac host from a phone yet.
