# Job card sweep gives up after a week

**Reason skipped:** retrying for longer means keeping helper links until a stop succeeds. A helper left this way holds no pre-approval, and Stop everything still stops it.
**Date:** 2026-12-12
**Where:** `crates/hq-tools/src/harness_session/job_card.rs` (`LOOK_BACK_SECS`)
**Remove when:** the link is kept until the helper is confirmed stopped.
