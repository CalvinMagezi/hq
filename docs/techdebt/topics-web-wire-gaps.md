# The topics web UI waits on four fields the contract does not carry yet

**Reason skipped:** the client contract (`docs/TOPICS_CONTRACT.md`, version 1) has no field for them, and the web client does not invent wire shape. Each is read defensively and absent today, so the UI degrades instead of breaking.
**Date:** 2026-12-04
**Where:** `apps/hq-web/src/lib/topicsApi.ts` (`CardItem.firstAt`, `CardItem.undoEvent`), `apps/hq-web/src/components/chat/FoldSuggestion.tsx`, `apps/hq-web/src/components/chat/TopicRows.tsx` (group row)
**Remove when:** the server session adds the fields below and the client reads them (each is a one-line change in `parseItem`).

What each costs today, and what to ask the server for:

* **Card `first_at`** (when the stretch began). Without it a card shows "Until 12:40 · 38 messages" where the board draws "11:02 to 12:40 · 38 messages".
* **Card `undo_event`** (the event that undoes the fold that made the card). Without it the fold line on the away card says "Away 1 h 04 min. Folded into 3 topics." but has no Undo, because an idle fold has no event id the client can pass to `POST /api/topics/events/{id}/undo`.
* **A fold offer** (R6: HQ suggests a fold). `FoldSuggestion` is built and tested (name, message ids, Fold, "Not now" remembered per topic on the device), but nothing on the wire says "HQ suggests folding these messages as X", so nothing draws it yet. A `meta.fold_offer: { name, message_ids }` on the assistant message would be enough.
* **Group names beyond three.** A group item names at most three topics, so a group of five shows "Taxes, Supplier quote, Reminders and 2 more" and its sheet lists three; the rest are found by search (the sheet says so).
