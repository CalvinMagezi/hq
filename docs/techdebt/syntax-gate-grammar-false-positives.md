# The pre-push syntax gate trusts tree-sitter grammars that can reject valid code

**Reason skipped:** the gate has to be deterministic and offline, and a grammar's gaps are not ours to patch in this change.
**Date:** 2026-12-16
**Where:** `crates/hq-syntax/src/check.rs`, `crates/hq-tools/src/github/write.rs` (`syntax_gate`)
**Remove when:** the grammars involved parse the cases below, or the gate gains a per-language allow list for known false positives.

`tree-sitter-kotlin-ng` reports an ERROR for a one-line `interface Shape { fun area(): Double }`
(a body-less `fun` inside a single-line brace body); the same interface on several lines parses.
A valid file the grammar rejects blocks a push: the `hq-edge` coder is told to repair it, and after
`max_syntax_fixes` repairs the session blocks with the report. The owner can still push by hand.
Templated YAML (`{{`) is skipped on purpose; other templating languages with a supported
extension are not.
