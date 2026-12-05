# Whole-task scenarios are not judged to the end, and real-model results are not counted

**Reason skipped:** the first version of the scenario evals checks what a phone is pointed at, offered,
withheld or asked about on its first move. Judging a whole task (the file came out right, the helper
reached a good result) needs a full model run and a grader, which is more than a skeleton should carry.
**Date:** 2026-12-04
**Where:** `crates/hq-agent/src/builder/scenarios.rs` (`Check::Model` rows, the ignored `real_model_first_moves`), `crates/hq-tools/src/scorecard/sources.rs` (the `scenarios` measure, "not measured")
**Remove when:** a real-model run has been done on the Mac a few times and the rows worth judging to the end are known.

The six `Check::Model` scenarios pass in CI without being run: only the scripted checks hold anything.
The real-model runner records the first move and prints it; it does not write a count anywhere, so the
Scorecard shows "not measured" for scenarios. When it does, store counts only (passed, total, date), never
the ask or the model's words.
