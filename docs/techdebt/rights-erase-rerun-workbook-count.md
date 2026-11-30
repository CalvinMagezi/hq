# A published workbook count of 0 does not mean none exist

**Reason skipped:** The snapshots are the only record of published workbook targets, and the erase sweeps all of them (each customer's, and any earlier run's), so a later or repeated erase cannot count them.
**Date:** 2026-11-30
**Where:** `crates/hq-rights/src/erase.rs`, `crates/hq-books/src/store.rs`
**Remove when:** the books keep a durable record of published targets that the sweep leaves alone.
