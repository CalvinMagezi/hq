# Canvas boards show as pages on the web only

**Reason skipped:** the phone has no note-pages view yet, and inline drawing of canvas blocks is its own change.
**Date:** 2026-12-24
**Where:** `apps/android`, `crates/hq-web/src/suite_pages.rs`

On the phone a canvas note shows its markup as a code block. Exported PNGs and JPGs do show in
chat. The web app draws boards under "See the pages"; the phone and inline chat should too.
