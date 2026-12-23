# Argument checking is still opt-in per tool

**Reason skipped:** the audit asked for strict arguments on by default after a schema-coverage test. `HqTool::checks_arguments` is `false` unless a tool opts in, because a check refuses any argument `execute` reads that `parameters()` does not list, and nothing yet proves that for a tool automatically. Turning it on for all tools would refuse real calls in the tools whose schemas are short of what the code reads. A coverage test needs a way to learn which arguments `execute` reads, which the trait does not give.
**Date:** 2026-12-19
**Where:** `crates/hq-tool-api/src/registry.rs` (`checks_arguments`, `arg_check.rs`); the tools that opted in are `inbox_clear`, `topic_manage`, `topic_read`, `session_search`, `settings_show`, the identity note and the spilled-result reader.
**Remove when:** each tool declares the argument names it reads next to its schema (or a derive builds `parameters()` from the same struct `execute` parses), so a test can compare the two and the default can flip.
