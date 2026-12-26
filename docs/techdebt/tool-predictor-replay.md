# The keyword ranker is not replayed against each turn's own catalogue

**Reason skipped:** history has no catalogue snapshots, and the shadow experiment must use existing records without adding telemetry. Its keyword replay uses the hints and tiering rules as they are now.
**Date:** 2026-12-22
**Where:** `crates/hq-web/src/tool_predictor/mod.rs`
**Remove when:** turns record which tools were deferred, or the report is retired.
