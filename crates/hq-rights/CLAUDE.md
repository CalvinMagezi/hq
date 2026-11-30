# CLAUDE.md for `crates/hq-rights/`

Data rights for the books. This slice is the inventory of places a customer's name can be
(`places.rs`, `PLACES`), a read-only `scan` that counts where the name appears, a read-only `locate`
that lists what the person can act on, and `erase_subject`, which removes the customer records only. Read
`docs/data-rights/README.md` first; `tests/places.rs` fails when it and `PLACES` disagree, so a new
place is a `Place` variant, a `PLACES` row and a README row together.

## Rules

- **The only write is `hq_books::remove_customer`.** `erase_subject` never rewrites, renames,
  deletes or vacuums free text, notes, other rows, files or logs; the rest is listed by `locate`.
  The outcome is `Remaining` (normal) or `Incomplete`; there is no "verified", HQ cannot prove a person is gone.
  After the books changed, a failed second look gives a report, never an error; only a removal that
  itself fails part way returns `BooksFailed` (rerun). Database files, logs and run state are counted by `locate`, never listed.
  Tests call it only through the temp-root guard in `tests/common.rs`.
- **No path to a model or the network.** `tests/boundary.rs` is a manifest allowlist, walks the whole
  lockfile closure of the normal dependencies (versioned entries included) and forbids reqwest,
  hyper, tokio, ureq and the model-facing crates, and requires every workspace crate to be listed as
  model-facing (may not list `hq-rights`) or not. `hq-backup` is a dev-dependency only: the
  backup-name rule is copied in `backup_name.rs` and `tests/backup_name.rs` holds it to the original.
  No `tracing`: the crate never logs, so it cannot log a name.
- **The `Located` list is sensitive.** Its paths and ids can contain the name: memory only, no
  `Serialize`, a `Debug` that prints counts, never written to disk. Other reports and errors carry
  counts and place keys only, never a name, path, table or column name, SQL text or OS message. `Needle` and `Roots` print no name or path in `Debug`. `Error` variants
  hold a code.
- **Nothing is skipped silently.** Every look not made adds to `Skipped`, `PlaceCount` or
  `DatabaseCount`, and `ScanReport::complete()` is false. A new skip path must do the same
  (`tests/gaps.rs`).
- **Opening SQLite can write.** `db.rs` picks the mode from the side files (see the README): plain
  read-only when `-wal` and `-shm` exist, `immutable=1` when no side file exists, skip when a `-wal`
  has data and no `-shm` or a `-journal` exists. Do not simplify it to one mode; `tests/scan.rs` and
  `tests/gaps.rs` pin each.
- **Never follow a link inside a root**, stream files in fixed chunks, skip a backup-named file only when it starts with the backup magic (`HQBACKUP`), walk
  a nested root once and keep no per-file set.
- **The schema is read at run time.** Every stored column of every table (FTS and generated columns
  included, any declared type) is searched as text. Do not add a table list;
  `a_table_added_later_is_reached_without_listing_it` fails.
- **A `Place` is one line in the `places!` list, one row in `PLACES` in the same order**; a missing
  or misplaced row fails to compile.
- **Say what it cannot see** (`LIMITS`, the `not_seen` places): ASCII case only, the listed
  spellings, binary files as bytes, other machines. A zero is never "gone".
- The library reads no environment variable and no `$HOME`: callers build `Roots`.
