# Scheduled spreadsheet, document and slide exports are never pruned

**Reason skipped:** `hq suite prune` was built for dashboard snapshots (newest 7 of each listed dashboard) and the new `suite.dashboard_refresh.files` exports have a different name shape. Teaching prune a second shape was a separate change from making the exports happen.
**Date:** 2026-12-04
**Where:** `crates/hq-cli/src/commands/start/daemon/tasks_periodic/suite_dashboard_refresh.rs`, `crates/hq-tool-api/src/files.rs` (`dashboard_snapshot_stem`), the prune command under `crates/hq-cli/src/commands/`
**Remove when:** prune also reports and moves the files named `<note>-<stamp>.<ext>` that `suite.dashboard_refresh.files` made, beyond the newest few of each.

A daily export of one note adds one file a day under `Exports/<yyyy-mm>/`. A workbook is tens of kilobytes, so this costs little for a few notes, but nothing removes the old ones. Until then the owner clears `Exports/` by hand.
