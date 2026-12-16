# DeepSeek peak rate ignores Chinese public holidays

**Reason skipped:** HQ has no holiday calendar. DeepSeek bills holidays off-peak, so HQ over-reports on those days.

**Where:** `peak_multiplier` in `crates/hq-llm/src/models.rs`.

**Date:** 2026-12-16
