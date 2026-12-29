# A model reply that starts with a byte order mark panics the stream reader

**Reason skipped:** RUSTSEC-2026-0733 has no patched release, and the parser sits inside `async-openai`, where HQ cannot strip the mark first.
**Date:** 2026-12-29
**Where:** `deny.toml`, `.cargo/audit.toml`, `crates/hq-llm`
**Remove when:** `eventsource-stream` ships a fix (upstream pull request 10), or `async-openai` is upgraded to one that does not use it. Then drop the two ignore entries.

Only a model provider the owner configured can send the stream, and the harm is one lost reply.
