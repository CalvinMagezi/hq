# Publish does not stop an overwrite of unread edits

**Reason skipped:** read back exists now (`hq_suite_exchange::read_back`), but wiring it into publish needs the file read and the snapshot compared, which belongs with the first caller.
**Date:** 2026-11-18
**Where:** `crates/suite/hq-suite-adapter/src/exchange.rs`
**Remove when:** publish calls `read_back` and refuses a file whose rows differ from its snapshot.

A recognised file is replaced even if a person edited it since the last publish.
