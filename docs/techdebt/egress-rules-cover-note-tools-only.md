# Folder rules cover HQ's note tools, not every way a note can leave

**Reason skipped:** the first version stops the ordinary reads. The rest needs file access
rules in the shell sandbox or a check on every outgoing request, which is a larger change.
**Date:** 2026-12-22
**Where:** `crates/hq-tools/src/egress_gate.rs`, `crates/hq-mcp/src/egress.rs`
**Remove when:** the gaps listed under "What it does not cover" in `docs/security/EGRESS.md` are
closed or accepted for good.

The likely next steps, in order of use: hide ruled folders from the bash sandbox, refuse to hand a
helper a ruled folder, and check the chat history again when the model changes. The ledger rows
carry a note's path but not a hash of its text, so a report cannot say which version was sent.
