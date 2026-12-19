# The tainted-launch card code is no longer reached

**Reason skipped:** removing the card's code touches the approval store's note format and about
thirty tests, which is too much to carry in the same change as always-on Drive and the handover work.
**Date:** 2026-12-19
**Where:** `crates/hq-tools/src/harness_session/tainted_launch.rs`, `crates/hq-agent/src/governance/governed_tool.rs`
**Remove when:** a release has run without the card and nothing reads `TAINT_NOTE` or `TASK_NOTE`.

`governed_tool::tainted_launch_note` returns `None`, so no helper start, resume or handoff raises
the card any more: after outside text the start is narrowed instead (see
`docs/security/PROMPT_INJECTION.md`). The pieces that built and bound that card are still in the
tree and unreached: `tainted_launch.rs` (`TAINT_NOTE`, `TASK_NOTE`, `describe`, `stored_text`, the
`MARKER_ARG` binding), its branches in `approval_note.rs` and `owner_approval.rs`, and
`governed_tool::mark_tainted_launch`. The fix is to delete the module and its callers.
