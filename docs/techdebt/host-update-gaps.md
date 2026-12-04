# Host update from chat: three gaps left on purpose

**Reason skipped:** the smallest safe flow replaces the host's own program file only, and a rollback that needs a new build to run first would need a second process this change does not add.
**Date:** 2026-12-04
**Where:** `crates/hq-host/src/update/mod.rs`, `crates/hq-tools/src/host_update/follow.rs`, `crates/hq-cli/src/commands/host_update.rs`
**Remove when:** a release has been applied from chat to a real computer and the Mac's launchd behaviour is known.

- A new build that cannot be executed at all (a bad signature the OS rejects, a missing library) is rolled back only by the boot count, which needs the service manager to keep restarting a process that never reaches `main`. A small watchdog outside the file being replaced would close it.
- Other copies of `hq` on the same computer (bridge, `~/bin/hq`, daemon, desktop app) are not updated by this; `scripts/install-hq.sh` still does that.
- Everything is unit tested against a stub updater and a scripted host; none of it has run against a real launchd service on a Mac.
