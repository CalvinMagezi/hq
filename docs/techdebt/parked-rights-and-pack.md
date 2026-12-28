# hq-rights and hq-pack are parked, not deleted

**Reason skipped:** neither crate has a caller (decision D6 of the 2026-12-19 deep audit, taken by the owner). Building and testing them on every run costs time for code nothing loads.
**Date:** 2026-12-19
**Where:** `Cargo.toml` (`exclude`), `crates/hq-rights/`, `crates/hq-pack/`
**Remove when:** something calls one of them. Delete the crate from `exclude`, add it to `members` and its path line to `[workspace.dependencies]`, then run its tests.

What was checked before parking: `cargo tree` and a search of every `Cargo.toml` showed no dependent for `hq-rights`; `hq-pack` had one, `hq-mods`, which used three small helpers (`parse_hex`, `contrast`, `is_hidden`). Those now live in `crates/hq-mods/src/looks.rs` with their tests. Both crates stay in git with their tests, so nothing is lost.

What parking switches off: `crates/hq-rights/tests/boundary.rs` (no model-facing crate may depend on `hq-rights`, and every new crate must be placed in a list) no longer runs. While nothing depends on `hq-rights` the rule holds by construction; bring the test back with the crate.

## Gaps to close before unparking `hq-rights`

- The scan and the locate step look at less than a person would expect: see the module docs, and
  check `places.rs`, `files.rs` and `db.rs` against what the vault holds by then.
- Erase removes one customer only. Other customers' names are not guarded, and an unmapped table is
  counted as not editable.
- A published workbook count of 0 does not mean none exist: the snapshots are the only record.

For `hq-pack`: pack defaults are checked for type only.
