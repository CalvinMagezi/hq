# Several questions in 15 minutes still push one by one, and the ladder is not configurable

**Reason skipped:** the brief asks that questions from several threads within 15 minutes fold into one push, and that the ladder (0, +30 min, +2 h) be a config setting (`pulse.ladder`). HQ has one main chat, so the repeats already fold (one frame and one push cover every waiting card), but each card's own first push goes through the web push gate, where an ask counts as urgent and is never folded. The ladder times are constants in `hq_core::pulse`.
**Date:** 2026-12-19
**Where:** `crates/hq-web/src/web_push/mod.rs` (`is_urgent`, the send loop), `crates/hq-core/src/pulse.rs` (`SECOND_TRY_SECS`, `THIRD_TRY_SECS`)
**Remove when:** two asks in one chat within 15 minutes are seen buzzing twice in real use, or the owner asks for other timings.
