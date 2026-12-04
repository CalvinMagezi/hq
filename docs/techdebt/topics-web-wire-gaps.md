# The topics web UI waits on a few fields the contract does not carry yet

**Reason skipped:** the client contract (`docs/TOPICS_CONTRACT.md`, version 1) has no field for them, and the web client does not invent wire shape. Each is read defensively and absent today, so the UI degrades instead of breaking.
**Date:** 2026-12-04
**Where:** `apps/hq-web/src/components/chat/TopicRows.tsx` (tag header, group row), `apps/hq-web/src/lib/topicsApi.ts` (`parseItem`)
**Remove when:** the server adds the fields below and the client reads them (each is a one-line change in `parseItem`).

Already asked for and agreed by the server session, read by the client as optional: card `first_at`, card `undo_event` (the fold line on the away card shows Undo only when every card has one), and `meta.fold_offer` (R6, `FoldSuggestion`).

Still open:

* **Tag header `message_count` and `settled_at`.** The board draws "52 messages · settled 19 November" under the #tag; the item carries only the topic and the stretch's time, so the header says "From 12 November".
* **Group names beyond three.** A group item names at most three topics, so a group of five shows "Taxes, Supplier quote, Reminders and 2 more" and its sheet lists three; the rest are found by search (the sheet says so).
* **Search match counts.** The board shows "4 matches" on a topic result; the search answer carries the topic, not how many of its messages matched, so the row shows its message count.
* **Message deep links.** A search hit that belongs to a topic opens that topic at the message. Notifications, quotes, stars and the Shelf have no message-level link on the web today, so `GET /api/topics/locate` is built into the client (`topicsApi.locate`) but nothing calls it yet.
