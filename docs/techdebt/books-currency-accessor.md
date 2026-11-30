# Books has no public currency accessor

**Reason skipped:** `hq-books` was outside the change that needed it.
**Date:** 2026-11-18
**Where:** `crates/suite/hq-suite-adapter/src/exchange.rs`, `crates/hq-books/src/store.rs`
**Remove when:** `Books::currency()` exists and `publish` stops taking `&Currency`.

Publish takes the currency from the caller, who could pass one that differs from the ledger's.
