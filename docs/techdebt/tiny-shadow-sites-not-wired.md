# Three call sites are not yet shadowed by a tiny head

**Reason skipped:** the first slice wired the six sites whose reference answer can be read straight
off the call. These three need a label or text contract first.
**Date:** 2026-12-20
**Where:** `crates/hq-daemon/src/tasks_periodic/session_supervisor.rs` (finished-session summary), `crates/hq-web/src/tasks_periodic/link_capture.rs` (page summary), `crates/hq-web/src/reply_notice.rs` (does this reply need the owner)
**Remove when:** each is a `Site` in `crates/hq-memory/src/tiny/site.rs` with one `tiny::label` or `tiny::text` call.

The session summary and the link summary are free text like the chat title (a text site with a rule
that writes the same kind of text). The needs-owner ping is a rule today with no model to be
compared with, so its reference would be the owner's later reaction.
