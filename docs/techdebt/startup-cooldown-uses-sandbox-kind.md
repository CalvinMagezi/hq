# A lane that never came up rests under the `sandbox` kind

**Reason skipped:** a new kind needs a table rebuild.
**Date:** 2026-12-17
**Where:** `crates/hq-tools/src/harness_session/fallback.rs`

`lane_health.kind` is checked against `auth`, `quota` and `sandbox`, so a startup failure is stored
as `sandbox` with the reason "it did not start". `hq-edge` refusals print the kind. Fix with a
migration that rebuilds the table with a `startup` kind.
