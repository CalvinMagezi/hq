# hq-edge sessions do not survive a restart

**Reason skipped:** Slice 3 of the edge plan (the handover engine) is where a half-done session is picked up again from the pull request and the stored phase; this slice only lands the native harness without resume.
**Date:** 2026-12-15
**Where:** `crates/hq-tools/src/harness_session/edge/`, `crates/hq-db/src/edge_sessions.rs`
**Remove when:** Slice 3 can resume a half-done edge session from the pull request and the stored phase.

A native `hq-edge` session is driven by a task inside the server process. When the process
restarts, the `edge_sessions` row keeps its phase, but nothing drives it any more: the helper
list shows it as gone, and `harness_session_stop` settles it as stopped. There is no resume, and
the checkout under `edge-work/<session_id>` is left on disk.

<<<<<<< HEAD
=======
`harness_session_handover` (slice 3) now starts a fresh edge session on the branch and pull request a
helper left (`branch`, `start_sha`, `pr_url` on the spawn), but it does not revive an edge session
that a restart orphaned: that one is still settled as stopped, and a person or the handover starts a
new one from the pushed branch. Remove this note when an orphaned edge session is picked up by itself.

A continued branch needs a git checkout: `resume_branch` in `github/edge.rs` refuses a tarball
checkout, which has no history, and the session then blocks with that reason.

>>>>>>> 040518a71 (Add harness_session_handover, the unified handover packet and engine)
Also left out here: the coder loop (`hq_agent::edge_coder::AgentCoder`) has unit tests for its
brief and its spend counting, but no test runs it against a live model provider.
