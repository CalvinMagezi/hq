# A read inside `read_script` counts as seen by the model

**Reason skipped:** the governed path does not know a call came from a script, and teaching it would touch every rule it keys on.
**Date:** 2026-12-23
**Where:** `crates/hq-agent/src/session/read_script.rs`, `crates/hq-agent/src/governance/governed_tool.rs`
**Remove when:** the governed path records a script's reads apart from the model's own.

`read_script` runs the session's governed tools, so a read inside a script does what a direct read
does, even when the script drops the text before returning:

- the egress ledger records a note as `sent` although only part of it, or none, reached the model
  provider (it over-reports, never under-reports);
- `read_file` inside a script satisfies the read-before-write check for that file.
