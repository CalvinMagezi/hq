# The formula reader's row and column caps count position, not content

**Reason skipped:** a caller that wants a friendlier refusal needs the file's real extent, which the streaming reader never builds; refusing is the safe default for a returned file.
**Date:** 2026-11-30
**Where:** `crates/hq-convert/src/ingest/sheet_formulas.rs`, `sheet_guard.rs`
**Remove when:** the reader reports a stray far cell as ignorable, or the exchange asks the person to delete it by name.

Row (20,000) and column (100) caps count the position of a cell, so one stray cell far away (`ZZ1`, or something in row 20,001) refuses an otherwise small returned file, and the message says only that the file has too many rows or columns. The tests `a_far_stray_cell_is_refused_without_building_a_grid` and the read back tests for `ZZ1` and row 20,001 pin this behaviour. The shared-formula half of the old note is done: a shared cell carries a `shared` flag and read back holds it.
