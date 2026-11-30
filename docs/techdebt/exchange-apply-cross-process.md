# Two processes applying one returned file at once can both add its rows

**Reason skipped:** the books write lock cannot be held around `add_row` (it is not reentrant), and nothing calls apply yet, so there is no second process.
**Date:** 2026-11-30
**Where:** `crates/suite/hq-suite-adapter/src/exchange_apply.rs`
**Remove when:** apply has a caller, and it either holds one lock across the tag check and the writes or `hq-books` offers an add that skips a source tag already present.

Inside one process the apply is serialised and each row carries a tag of the file's hash, so an
interrupted run repeats safely. Two processes that both pass the tag check before either writes can
add the same rows twice. Draft edits and the state record are not affected. The same gap
exists for an owner edit in HQ landing between apply's read of the ledger and its write.

Also after a crash: a correction draft the owner deleted before the resume is added again, since its tag went with its row.
