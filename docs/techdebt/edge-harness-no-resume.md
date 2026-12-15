# hq-edge sessions do not survive a restart

**Reason skipped:** Slice 3 of the edge plan (the handover engine) is where a half-done session is picked up again from the pull request and the stored phase; this slice only lands the native harness without resume.
**Date:** 2026-12-15
**Where:** `crates/hq-tools/src/harness_session/edge/`, `crates/hq-db/src/edge_sessions.rs`
**Remove when:** Slice 3 can resume a half-done edge session from the pull request and the stored phase.

A native `hq-edge` session is driven by a task inside the server process. When the process
restarts, the `edge_sessions` row keeps its phase, but nothing drives it any more: the helper
list shows it as gone, and `harness_session_stop` settles it as stopped. There is no resume, and
the checkout under `edge-work/<session_id>` is left on disk.

Also left out here: the coder loop (`hq_agent::edge_coder::AgentCoder`) has unit tests for its
brief and its spend counting, but no test runs it against a live model provider.
