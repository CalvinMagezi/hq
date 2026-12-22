# Quieter driver wakes leave two shortcuts

**Reason skipped:** shared turns need per-helper isolation first; the rest is small next to its cost.
**Date:** 2026-12-22
**Where:** `crates/hq-web/src/session_driver/quiet.rs`, `crates/hq-web/src/session_driver.rs`
**Remove when:** helpers of one chat can share a turn safely and the fingerprint is stored.
- Each helper's event still starts its own chat turn. Sharing one needs: no helper's output able to
  steer another, per-helper replies and work stamps, and wakes that survive a busy chat.
- The check-in fingerprint lives in memory, so the first check-in after a restart runs a turn.
- The fingerprint reads only the first tool lines of a screen, and does not see task comments or
  checkpoints. The five-skip cap bounds how long such a change goes unread.
