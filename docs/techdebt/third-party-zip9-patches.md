# A zip 9 patch in the root Cargo.toml

**Reason skipped:** `docx-rs` was one of the last crates on zip 8.6.0 (critical and high advisories) and
has no release on zip 9. A patch is the smallest way to drop zip 8 today.
**Date:** 2026-12-05
**Where:** root `Cargo.toml` (`[patch.crates-io]`), `deny.toml` (`allow-git`)
**Remove when:** `cargo info docx-rs` shows a release that depends on zip 9.

`docx-rs` comes from upstream git at commit `3b959fa` (2026-11-15, on zip 9, unreleased). When it ships,
delete the patch line and the `allow-git` entry.
