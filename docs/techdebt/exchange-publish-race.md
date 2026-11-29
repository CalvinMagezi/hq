# A save between the final check and the rename is lost

**Reason skipped:** a file cannot be locked across a rename with the tools in use.
**Date:** 2026-11-18
**Where:** `crates/suite/hq-suite-adapter/src/exchange.rs`
**Remove when:** read back can notice the lost edit, or a lock is available.

Publish compares the existing file (same file, size, time) right before swapping it, and a new file is
created exclusively, so only an existing file has a window: a save in the microseconds between that
comparison and the rename is replaced. A crash between the workbook rename and the snapshot rename
leaves a snapshot whose `workbook_sha256` does not match the file; read back must check it.
