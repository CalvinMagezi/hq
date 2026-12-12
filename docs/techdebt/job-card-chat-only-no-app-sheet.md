# A job card shows on the ordinary approval card only, with no job panel in the apps

**Reason skipped:** the slice reuses the existing approval card (title, verb and text from `approval_note`) so no new screen or colour was needed. Ending a card or seeing minutes left is done by asking the chat (`job_card` status or end).
**Date:** 2026-12-12
**Where:** `crates/hq-tools/src/approval_note.rs`, `crates/hq-tools/src/job_card.rs`
**Remove when:** the apps list cards in force with an End button (reads `job_cards`, ends through the same `hq_db::job_cards::end_scope`).
