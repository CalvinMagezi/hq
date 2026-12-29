# Jobs HQ splits off are not held apart when a shell command writes the same file

**Reason skipped:** `hands` sees the writes HQ's own note and file tools make. What a shell command
will write cannot be told from its words.
**Date:** 2026-12-29
**Where:** `crates/hq-tools/src/hands.rs`
**Remove when:** shell commands run by parallel jobs work in folders of their own, the way coding
helpers do (`harness_session/checkout.rs`).

Today only the description of `split_work` tells the model to keep work on one file in one part.
