# Jobs HQ splits off are not held apart when they write the same file

**Reason skipped:** one screen and one browser are held (`hands`). A file or folder hold needs to
read what a shell command will write, which needs its own design.
**Date:** 2026-12-28
**Where:** `crates/hq-tools/src/split_work.rs`, `crates/hq-tools/src/hands.rs`
**Remove when:** HQ's own writes take a hold the way coding helpers do (`harness_session/checkout.rs`).

Today only the tool's description tells the model to keep work on one file in one part.
