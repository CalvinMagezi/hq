# `BashSettings::read_only` has no caller since the orchestrator role went

**Reason skipped:** the investigation-only shell (always sandboxed, no network, nothing durable writable) is a tested capability that a later feature, such as a read-only helper, may want; deleting it with the role would also delete its sandbox tests.
**Date:** 2026-12-04
**Where:** `crates/hq-agent/src/bash_sandbox.rs` (`BashSettings::read_only`, `SandboxContext::read_only`), `crates/hq-agent/src/bash_sandbox/tests.rs`
**Remove when:** nothing has used it for a release, or a read-only helper starts using it.

Only the orchestrator role built a read-only shell. The role is removed, so the constructor is reachable from tests only.
