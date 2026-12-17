# The autonomous pipeline only takes builders that are linked to a task

**Reason skipped:** the review prompt, the fix-round cap (`pipeline:<task id>`), the park state and the PR title all hang off a task, and giving a taskless builder a stand-in would have changed every one of those functions in a slice about scope and settlement.
**Date:** 2026-12-17
**Where:** `crates/hq-web/src/session_driver/pipeline.rs` (`route`, `task?`)
**Remove when:** a driven builder can carry a branch-keyed round counter and a title of its own (or `harness_session_spawn` always links a task).

A driven builder on a granted `hq/*` branch that has no linked task finishes into the ordinary driver
flow: the chat gets a turn and decides, as before. It is never reviewed or published by the pipeline on
its own. Reviewers and exits for such a builder follow the same rule.
