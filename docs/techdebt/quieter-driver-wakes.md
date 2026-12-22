# Quieter driver wakes leave a few shortcuts

**Reason skipped:** each is small next to the cost it saves, and none can make a helper silently stuck.
**Date:** 2026-12-22
**Where:** `crates/hq-web/src/session_driver/quiet.rs`, `crates/hq-web/src/session_driver/batch.rs`, `crates/hq-web/src/session_driver.rs`
**Remove when:** the fingerprint is stored on the session row and the per-session turn count reads `driver.session_ids`.
- The "nothing new" fingerprint for a check-in lives in memory (`session_driver/quiet.rs`). After a
  restart the first check-in of each driven helper runs a turn. Persisting it needs a column on
  `harness_sessions`; not worth a migration for one extra turn per restart.
- A check-in on an unchanged helper is never forced through, however long it stays unchanged. A
  silent screen is the supervisor's `stalled` wake, which is untouched. A helper that is working
  but whose screen prints no tool lines and shows no status change relies on that wake too.
- A batched turn records `driver.session_id` for its first session only (`driver.session_ids`
  lists all). `drive_turns_today` and the work stamp therefore count a batched turn against the
  first session. The daily per-session cap can run slightly under for the others.
- Chain, pipeline, charter and review-verdict wakes still start their own turns; only the plain
  driver turn is batched.
- Preloading tools into driver turns (342 of 650 wake turns spent a step on `tool_search`) is not
  done: the deferred-tool loading is not in `hq-agent/src/builder/tools.rs` as a small switch, and
  it needs its own change with measurements.
