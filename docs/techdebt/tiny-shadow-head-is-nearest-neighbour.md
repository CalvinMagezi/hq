# The shadow head is a nearest-neighbour vote, not a trained classifier

**Reason skipped:** shadow mode needs a head that starts the day the first answers arrive, with
nothing to train or ship. The vote over stored embeddings does that, and scores itself on unseen
inputs.
**Date:** 2026-12-20
**Where:** `crates/hq-memory/src/tiny/head.rs`
**Remove when:** B4 (first live heads) trains a linear head on the MacBook Pro from the stored
`tiny_shadow_runs` embeddings and compares it with this one on the same rows.

It loads up to 400 examples per run (about 400 KB read) and scans them. That is fine at today's
call rates and would not be at hundreds of calls a minute.
