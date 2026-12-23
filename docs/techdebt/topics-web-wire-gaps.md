# The topics web UI still misses a few things the boards draw

**Reason skipped:** the web client does not invent wire shape. What the contract (`docs/TOPICS_CONTRACT.md`) does not carry is absent from the page, so the UI degrades instead of breaking.
**Date:** 2026-12-04
**Where:** `apps/hq-web/src/components/chat/TopicRows.tsx` (tag header, group row), `apps/hq-web/src/lib/topicsApi.ts` (`parseItem`)
**Remove when:** each line below is built or dropped on purpose.

* **Tag header `message_count` and `settled_at`.** The server sends both on a tag header. The web's
  `parseItem` drops them, so the header says "From 12 November" and not "52 messages · settled 19 November".
* **Group names beyond three.** A group item names at most three topics, so a group of five shows "Taxes, Supplier quote, Reminders and 2 more" and its sheet lists three; the rest are found by search (the sheet says so).
* **Search match counts.** The board shows "4 matches" on a topic result; the search answer carries the topic, not how many of its messages matched, so the row shows its message count.
* **Message deep links.** A search hit that belongs to a topic opens that topic at the message. Notifications, quotes, stars and the Shelf have no message-level link on the web today, so `GET /api/topics/locate` is built into the client (`topicsApi.locate`) but nothing calls it yet.
