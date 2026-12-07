# A standing rule does not link back to the message it came from

**Reason skipped:** the rule is the owner's own sentence, which says what it came from, and the
post-turn hook is given the turn's text, not its message id. Linking needs the id carried through
the hook, which is the same plumbing as memory source links.
**Date:** 2026-12-06
**Where:** `crates/hq-agent/src/native_hq/ingest.rs`, `crates/hq-db/src/standing_rules.rs`
**Remove when:** memories and rules both carry a source message id and the card shows "from your
message on <date>" with a jump to it.

Also left on purpose: rules have no CLI (`hq memory rules`) and no screen of their own, only the
Memory card in chat, and a rule's wording cannot be edited from the card (drop it and say it the way
you want).
