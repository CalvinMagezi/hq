# A returned workbook with a pasted web link is refused whole

**Reason skipped:** the reader's guard refuses every external relationship, hyperlinks included, and relaxing it was out of scope for read back.
**Date:** 2026-11-30
**Where:** `crates/hq-convert/src/ingest/sheet_guard.rs`
**Remove when:** the guard tells a hyperlink (never opened or followed) from an external link or object, with a test for each.

Pasting a URL into a cell can make a spreadsheet program add a hyperlink relationship, and the
person then gets "links to other workbooks" for the whole file. The ledger columns are a name, a
date and an amount, so it is rare, but it is the likeliest false refusal.
