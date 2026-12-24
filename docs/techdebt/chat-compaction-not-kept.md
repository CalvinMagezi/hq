# A compaction in a chat is not kept for the next message

**Reason skipped:** it takes hundreds of kilobytes in the newest messages of a chat, which is rare, and the fix adds state to keep in step.
**Date:** 2026-12-23
**Where:** `crates/hq-agent/src/session/context.rs` (`compact`), `crates/hq-agent/src/fold/mod.rs`

A chat turn starts from the saved history, so when that history alone is past the compaction
threshold (75% of the model's window), each message summarizes the same old messages again. It stops
once the fold has moved them out of the newest 20. Seen on a real build with a pasted text of
220,000 characters that was also said back: one extra summary call of 1.3 MB per message.

The way out is to
keep the last summary per chat in memory with a hash of the messages it covers, and put it back when
the next turn starts with the same ones.
