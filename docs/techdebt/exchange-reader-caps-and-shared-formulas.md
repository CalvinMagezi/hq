# Formula reader caps are positional and shared formulas are not expanded

**Reason skipped:** the diff that needs shared-formula text is a later change.
**Date:** 2026-11-18
**Where:** `crates/hq-convert/src/ingest/sheet_formulas.rs`, `sheet_guard.rs`
**Remove when:** read back lands and carries a shared-formula flag and an unsure-formula flag.

Row and column caps count the position of a cell, so a stray far cell is refused even if the sheet is
nearly empty. A shared formula is read without expansion (expanding one makes calamine allocate by an
index from the file): the anchor cell holds its template text and every cell that continues it holds
an empty formula string, which means "a formula, text not expanded". Read back needs a real flag for it.
