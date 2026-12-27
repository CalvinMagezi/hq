# Section match cut-offs are not tuned on real questions

**Reason skipped:** tuning needs the owner's question sheet run on a release with the section index.
**Date:** 2026-12-27
**Where:** `crates/hq-db/src/sections/mod.rs` (`STRONG`, `strength`)

**Remove when:** `strong`, `weak` and `none` have been checked against `hq vault score` results and
the threshold set from them.
