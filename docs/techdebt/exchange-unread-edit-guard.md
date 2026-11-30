# Publish does not stop an overwrite of unread edits

**Reason skipped:** reading edits back is a later change, so there is nothing yet to compare against.
**Date:** 2026-11-18
**Where:** `crates/suite/hq-suite-adapter/src/exchange.rs`
**Remove when:** read back lands and publish refuses a file whose rows differ from its snapshot.

A recognised file is replaced even if a person edited it since the last publish.
