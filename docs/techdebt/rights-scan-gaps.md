# The data-rights scan has four known gaps

**Reason skipped:** the first slice of `hq-rights` is a read-only count, and each gap needs either a new dependency or a decision the later slices make.
**Date:** 2026-11-29
**Where:** `crates/hq-rights/src/files.rs`, `crates/hq-rights/src/db.rs`, `crates/hq-rights/src/places.rs`
**Remove when:** the erase slice lands and the places page is built.

- A file swapped for a pipe between listing and opening could block the scan. Opening with
  `O_NONBLOCK | O_NOFOLLOW` needs `libc` or a unix-only extension; the walk checks the type first.
- A database with no `-wal`, `-shm` or `-journal` is opened `immutable=1` so SQLite creates no side
  file. A writer starting mid-scan can make that read inconsistent, and the mode is chosen before the
  open, so a side file can be made in the gap. The scan reports this (`side_files_changed`) and
  cannot prevent it.
- The Windows form of the `immutable=1` URI (`db.rs`, `uri_of`) is written and has not been run on
  Windows.
- The words for each place live in `PLACES` (`places.rs`), not in `apps/strings/en.yaml`, because
  adding keys there means regenerating the strings outputs owned by other work. Move them when the
  screen is built, and extend `tests/places.rs` to read `en.yaml`.
