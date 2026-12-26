# Test binaries from newer cargo use the real approval key

**Reason skipped:** found while testing an unrelated change (MCP 2026-07-28); it needs its own look.
**Date:** 2026-12-26
**Where:** `crates/hq-core/src/approval_key.rs` (`resolve_key_path`)
**Remove when:** test binaries are recognised wherever cargo puts them.

A test binary is told apart by sitting in a `deps` folder. Cargo 1.100 puts it under
`target/debug/build/<crate>/<hash>/out/`, so a test run there makes and uses `~/.hq/approval.key`,
and `signing_in_a_test_process_works_without_a_home_key` fails once that file's folder is the
config folder.
