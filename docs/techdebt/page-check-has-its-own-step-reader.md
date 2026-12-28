# The coder's page check reads check-file steps with its own code

**Reason skipped:** `ekyuma check` was not released when `web_check` was built, and HQ pins Ekyuma by tag.
**Date:** 2026-12-27
**Where:** `crates/hq-tools/src/e2e/checkout/steps.rs`
**Remove when:** HQ pins an Ekyuma release that has `ekyuma check` as a library, with a way to answer a run from memory.

`steps.rs` reads a snapshot's text back and applies the same step words as Ekyuma's check files. A change
to the snapshot's line format or to a step's meaning has to be made in both places. The page check
also gives no accessibility audit, and finds a file asked for with a query only when the site's files
write that query out, since the engine's recording matches addresses exactly.
