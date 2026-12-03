# A held send with Undo and an "allowed offline" state were drawn but not built

**Reason skipped:** The design boards show a send that waits a few seconds so it can be undone, and an approval that was allowed while HQ could not be reached. A search of the web app, the server, the agent and the phone found no code path for either, so they are new work, not a styling pass. The handoff board names the hold state as out of the second slice.
**Date:** 2026-12-03
**Where:** `apps/hq-web/src/components/chat/ChatApprovals.tsx`, `apps/hq-web/src/components/ui/ApprovalCard.tsx`
**Remove when:** the server can hold an approved send for a short window and report a state for an answer given while offline.

The card has Allow once, Decline, a busy state and an error line. It has no "sent, undo for N seconds" line and no "allowed, waiting to reach HQ" line, so a person on a weak connection sees the busy state until the answer lands.
