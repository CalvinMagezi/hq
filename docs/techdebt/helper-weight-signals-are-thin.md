# Helper weight reads only the brief, the owned paths and the diff

**Reason skipped:** the first version counts what every start already carries; a task's estimate, its linked files and the history of similar work are not read yet.
**Date:** 2026-12-18
**Where:** `crates/hq-tools/src/harness_session/weight.rs`, `crates/hq-tools/src/harness_session/failover.rs`, `crates/hq-tools/src/a2a.rs`
**Remove when:** a start on a task reads the task's estimate and delegations and failover replacements carry the weight of the work they replace.

Two starts still rank as standard work: a delegation (`a2a::choose_worker_agent`) and a replacement
after a lane failed (`failover.rs`). The default lane ceilings are a guess by agent name; the owner's
`harness_profiles.<name>.weight` replaces them. Code is never light without a hint, because a short
brief says little about how hard a change is.
