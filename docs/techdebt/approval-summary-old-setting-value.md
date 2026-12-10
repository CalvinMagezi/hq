# An approval card's setting summary shows the new value but not the current one

**Reason skipped:** the current value lives in the config file, and `approval_from_row` runs for
every row of every inbox list (the web polls every few seconds), so reading the file there was left
out. The value as it stood when HQ asked is already in the request's words, one tap away under Details.
**Date:** 2026-12-10
**Where:** `crates/hq-tools/src/config_edit.rs` (`summary`), `crates/hq-web/src/notifications_api.rs` (`approval_from_row`)
**Remove when:** the current value is stored with the approval when it is made (beside `owner_approvals.args`) and the summary reads it from there.
