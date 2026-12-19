# Phone-control audit lines only flush when the next control event happens

**Reason skipped:** the foundation has no actions yet to produce a steady stream, and a periodic job would add a wake-up the phone's battery wake-up audit is trying to remove.
**Date:** 2026-12-18
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/control/PhoneControl.kt` (`flushSoon`)
**Remove when:** a hub poll already running (not a new alarm) calls `ControlAuditFile.flush`, or the queue is seen to sit unflushed for hours on a real phone.

Lines wait in `control-audit.log` (500 lines, oldest dropped first) until the next control event or a Stop triggers a flush. If HQ is down for a long stretch with heavy control use, the oldest lines can roll off before they reach the vault.
