# Publish applies no rule to a target outside the vault

**Reason skipped:** nothing calls publish yet, so there is no caller to take a rule from.
**Date:** 2026-11-29
**Where:** `crates/suite/hq-suite-adapter/src/exchange.rs`
**Remove when:** the first caller (the CLI or a tool) restricts targets to the vault or the configured exchange folder.

Inside the vault a target in a private or dot folder is refused, and a vault that cannot be resolved
is a refusal. Outside the vault any creatable path is written (a new file, or a file HQ published to
that exact path). Whoever calls publish must restrict the target first.
