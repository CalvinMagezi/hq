# The phone's host-only daemon jobs are a hand-kept name list

**Reason skipped:** a task that reports its own next due time (and whether it has any work at all) needs every task function to change its return type, which is a larger change than this idle-cost pass.
**Date:** 2026-12-19
**Where:** `crates/hq-cli/src/commands/start/daemon/mod.rs` (`MOBILE_NEEDS_HOST_DAEMON_TASKS`, `set_deadlines`)
**Remove when:** daemon tasks return a next due time and an "idle" answer, so the scheduler needs no list.

Only the reminders task has a deadline from the database today. The rest still run on a fixed interval, and a phone with no
computer paired skips seven of them by name.
