# Removing one customer stops every published workbook being replaced

**Reason skipped:** a snapshot is deleted without being read, so removal cannot depend on parsing it.
**Date:** 2026-11-29
**Where:** `crates/hq-books/src/store.rs` (`remove_customer`), `crates/suite/hq-suite-adapter/src/exchange.rs`
**Remove when:** publish offers an explicit replace for a file that carries HQ's marker, or removal rewrites only the snapshots that name the customer.

After any removal, publishing over an earlier workbook is refused until the person moves or deletes
it. The reader also refuses a workbook holding an external hyperlink, which a person editing it can
add; read back must decide whether to allow hyperlinks.
