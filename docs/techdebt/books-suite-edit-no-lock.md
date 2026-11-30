# A Suite cell edit does not take the books lock

**Reason skipped:** the Suite store and `hq-books` are separate crates that must not depend on each other, and the fix needs a shared lock convention agreed with both.
**Date:** 2026-11-29
**Where:** `crates/suite/hq-suite-store/src/fsx.rs`, `crates/hq-web/src/suite_api.rs`, `crates/hq-books/src/store.rs`
**Remove when:** the Suite's write path takes the advisory lock on `_data/books/.lock` for a note under `_data/books/`, or refuses that folder.

`hq-books` holds an in-process mutex and a file lock on `_data/books/.lock` for every write. The
web Suite API and the PWA edit any vault path, `_data/books/*.md` included, and take no lock. A
books write and a cell edit made at the same moment can each read the old note, and the later
rename drops the other change. The Suite's atomic write now keeps the file mode, so a 0600 note stays
0600. Fix: have `fsx::atomic_write` lock `.lock` beside any file under `_data/books`.
