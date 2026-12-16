# The advisor ranks models by words in their names

**Reason skipped:** the repo has no model tier table, and building one was outside slice S1 of the native advisor.
**Date:** 2026-11-19
**Where:** `crates/hq-tools/src/advisor/select.rs`
**Remove when:** a shared model capability table exists (or backends declare a tier in config), so `tier()` can read it.

`hq_advise` with `depth: "deep"` prefers a stronger model from another family. Strength is guessed from
words in the model name (`mini`, `flash` and `haiku` rank low; `opus`, `pro` and `ultra` rank high). A new
model name that matches none of them ranks in the middle, which only changes the order tried, never whether
a different family is chosen.
