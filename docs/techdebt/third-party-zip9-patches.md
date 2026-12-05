# Two zip 9 patches in the root Cargo.toml

**Reason skipped:** `docx-rs` and `transmutation` were the last crates on zip 8.6.0 (critical and high
advisories) and neither has a release on zip 9. A patch is the smallest way to drop zip 8 today.
**Date:** 2026-12-05
**Where:** root `Cargo.toml` (`[patch.crates-io]`), `third_party/transmutation` (see its `FORK.md`), `deny.toml` (`allow-git`), `Dockerfile.test` (`COPY third_party/`)
**Remove when:** `cargo info docx-rs` and `cargo info transmutation` show releases that depend on zip 9.

`docx-rs` comes from upstream git at commit `3b959fa` (2026-11-15, on zip 9, unreleased). `transmutation`
is a copy of 0.3.5 with only the zip requirement raised. When each ships, delete its patch line; when
both are gone, delete `third_party/transmutation`, the `allow-git` entry and the Dockerfile line.
