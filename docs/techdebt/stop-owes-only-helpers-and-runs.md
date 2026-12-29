# Stop everything retries only helpers and background runs on a cut-off computer

**Reason skipped:** helpers and background runs have a row HQ can retry from. The rest lives in
memory or has no record of which computer and which item was left open.
**Date:** 2026-12-29
**Where:** `crates/hq-web/src/stop_everything.rs`, `crates/hq-tools/src/harness_session/owed_stops.rs`
**Remove when:** a press that misses a computer finishes all of these there once it answers.

Not tried again: terminals HQ keeps open (`host_terminal`), ctrl+c in desktop app terminals it
opened for an agent, browser acting permissions held by a host, and programs a helper left running.
Each is named in the press's report. HQ's own permissions for them are gone at once.
