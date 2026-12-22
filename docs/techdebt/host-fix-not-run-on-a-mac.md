# `host_fix` has not been run on a real Mac

**Reason skipped:** it was built and run on Linux only. The Mac paths (`launchctl print` and `kickstart`, `ps -axEww` for HQ's mark, `pmset sleepnow`, the `loginwindow` restart event, the FileVault and automatic-login checks) are tested against sample text. The restart event may need the Automation permission for the host, which only a real Mac can tell. A helper under the `bwrap` sandbox and a real service restart under a service manager were not run either.
**Date:** 2026-12-22
**Where:** `crates/hq-host/src/ops/`
**Remove when:** a look, a bridge restart, a stopped left-over and a sleep have been run on the Mac from the phone.
