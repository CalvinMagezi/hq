# Locate and erase look at less than they may seem to

**Reason skipped:** The fix pass did only the listed items; each finding below was left on purpose.
**Date:** 2026-11-30
**Where:** `crates/hq-rights/src/locate.rs`, `crates/hq-rights/src/locate_db.rs`, `crates/hq-rights/src/erase.rs`, `crates/hq-books/src/store.rs`
**Remove when:** each line below is fixed or a screen states it to the person.

- Names under 3 characters are refused; files over 8 MiB and binary files count every hit as whole, and very large database values load whole.
- Review A 1: erasing one customer sweeps every customer's exchange snapshots (each holds the whole ledger), so all published workbooks are forgotten. Documented, not narrowed.
- Review A 7: `RemovalStage` and `remove_customer_failing_before` are `pub` (hidden); a feature flag would close it.
- Review A 8: two scratch files from the earlier attempt may remain in the OS temp folder; the owner deletes them.
- Counts (`found_before`, not editable hits) include the database file's raw bytes as well as its rows.
- Ledger rows behind a hand deleted customer line are reported, not removed, by `erase_subject`.
- The books read only the first sheet block of a note, so a row pasted into a second block is neither shown nor removed.
- Review B 1: compressed or container files (PDF, DOCX, XLSX, gzip) hold no raw name, so they show nothing; they are not detected or counted.
- Review B 3: a real backup under a different file name is read as bytes, not counted as a backup.
- Review B 4: links met are counted in `Located::links_not_followed` but do not change the outcome.
- Review B 6: BLOB values in the database are not read and not counted by locate.
- Review B 8: other Unicode case and other normalization are not matched.
- Review B 10: a database row mapped to a note that no longer exists (a tombstone, `note_prev`, `vault_cache`) is listed as a note, and a live note can appear as both a file and a note.
