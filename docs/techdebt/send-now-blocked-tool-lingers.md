# Send now cannot interrupt a tool that is blocked inside synchronous code

**Reason skipped:** Send now (and Stop) end a reply by aborting its task. An abort takes effect only where the task awaits. Most task and note tools do their database work in plain synchronous code inside an async fn, so a call blocked there finishes before the abort lands. The owner's chat is freed at once (the slot is gone, `turn_end` is sent, the new reply starts), but the old call runs on in the background until it returns.
**Date:** 2026-12-18
**Where:** `crates/hq-web/src/ws/mod.rs` (`end_chat_turn`), the task tools in `crates/hq-tools/src/tasks/`
**Remove when:** long database reads run through `spawn_blocking` with a deadline, or the session gives each tool call a cancellation signal.

The reply a lingering call belongs to is already saved as stopped, and its result is never recorded, so nothing is half applied that was not half applied before. A write that was in flight when the abort landed either commits whole or not at all (SQLite transaction).
