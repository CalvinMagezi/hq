# Parts of the new look that exist on one surface only

**Reason skipped:** The boards for "While you were away" show it on the phone and the 820 px web chat. The web card is built from the updates list HQ already holds and a "last left" time kept in the browser, so it only knows about updates this browser has loaded, not the whole of what a phone saw.
**Date:** 2026-12-03
**Where:** `apps/hq-web/src/lib/awayCard.ts`, `apps/hq-web/src/components/chat/AwayCard.tsx`
**Remove when:** HQ keeps a per-device "last seen" mark so the web and the phone can agree on what was missed.

The Ask HQ field in a note finds its answer by matching the sent text in the main chat. Two identical questions sent within a minute of each other from the same note would show the first answer for both. A message id returned by the server on send would remove the guess.
