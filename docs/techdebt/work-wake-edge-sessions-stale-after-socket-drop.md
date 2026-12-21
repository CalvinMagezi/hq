# The work wake lock can count an edge session that ended while the socket was down

**Reason skipped:** the cap (6 hours, then off until the work list is empty) bounds the cost, and the coordinator already checks each remembered session when the chat socket reconnects (`EdgeProgressCoordinator.reconcile`).
**Date:** 2026-12-20
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/WorkWake.kt` (`liveEdge`)
**Remove when:** the phone measures how often a socket drop leaves an edge session in a running phase; if it happens, count an edge session only while the socket is up or its last frame is under 30 minutes old.
