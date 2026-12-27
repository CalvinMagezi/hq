# State lines read less than a person would

**Reason skipped:** plain rules cover the lines the owner asked for; wider matching waits for real use.
**Date:** 2026-12-27
**Where:** `crates/hq-db/src/sections/state.rs`
**Remove when:** real use shows these limits do not matter, or each is fixed.

- `Closed (date):` closes the open question it shares half its words with, or else the last open one
  above it in the same note. A question cannot be closed from another note.
- Who typed a line is read from the kept versions of the note. With 20 kept versions, older ones may
  be gone, so nobody is named, even when the owner typed it.
- A link is matched by path or by a file name only one note has. Aliases are not read.
- `vault_state`, search marks and the health items wait for the first index build.
