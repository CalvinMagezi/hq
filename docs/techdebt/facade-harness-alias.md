# `hq_tools::harness_alias` is a re-export

**Reason skipped:** moving every caller was outside the routing change.
**Date:** 2026-12-17
**Where:** `crates/hq-tools/src/harness_alias.rs`
**Remove when:** no caller names `hq_tools::harness_alias`.

`canonical_name` moved to `hq_core::harness_alias` so `hq-db` and the config can use it. The old
path stays for its callers in `hq-tools`. Remove it when they name `hq_core` directly.
