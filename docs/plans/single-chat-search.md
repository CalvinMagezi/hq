# Search for the single long chat: findings and ranked plan

Status: 2026-12-02. Steps 1 and 2 built (server and web); the rest waits on the cutover and the Android follow-up.

## The one assumption to confirm

"On device" is read here as "on HQ's own machine, with no third-party service". The phone is a
client of the HQ server (`HqClient` calls `/api/threads/...`), so there is no chat database on the
phone to search. Search runs in HQ's SQLite, and the phone sends the query and renders about 30 rows.
A phone-side copy of the whole history would also fight the app lock, which promises no offline copy.
Everything below keeps that shape. Only model files already used for notes would ever be fetched.

## What I found (by reading the code; the benchmark was run)

1. **Search silently skips most of the main chat.** `thread_search_api.rs` hardcodes
   `platform: Some("web")`, and the query compares that against `COALESCE(recorded_via, thread platform)`.
   Since #778 every message records where it was written, so anything sent from the phone
   (`android`), desktop, Telegram or Discord is filtered out. Only messages typed in the web app match.
   This is the biggest fault, and it is a one-line scope fix plus a test. (I read it, I did not run it.)
2. **Android has no message search.** `ChatsFilter.byTitle` filters the loaded chat list by title and
   preview. With one chat there are no titles to match, and that sheet is being removed.
3. **Typing feels broken.** Each word must match whole (porter stemming only), so "mba" finds nothing
   until "Mbarara" is complete. The "any word" fallback only runs when the all-words search is empty.
   The web list also blanks to a spinner on every pause, which flickers.
4. **Ranking ignores time.** It is BM25 only. In one chat that spans a year, last week and last January
   rank the same.
5. **Results carry too much and say too little.** Each hit ships the full message text (a long reply is
   kilobytes, times 30) and does a title lookup and a fold lookup per hit. Every row would also read
   "main chat". The row's identity has to be when, who and where it was written.
6. **Speed is not the problem.** I built 200,000 messages (349 MB) in SQLite FTS5 with HQ's tokenizer.
   Searches where the words are in nearly every message took 170 to 300 ms. Normal words took under
   2 ms. A year of the owner's use is more likely 20,000 to 50,000 messages. No new index is needed. The
   cost on a phone is the network payload and the flicker, both fixable.
7. **Meaning search exists but is not used for chat.** Model2Vec `potion-base-8M` runs on the host
   (about 36 MB, under a millisecond per text). Today it embeds notes, memories and fold summaries.
   Fold summaries are searched by meaning only for the model's own tool, not for the owner's search.
8. **Jumping to a place exists only on the web, as a read-only sheet.** Android pages upward from the
   newest message only. Old threads will have no list once the cutover lands, so search is the only
   way back into them, and a hit in an old thread needs somewhere to open.

## What intuitive means for this chat

- One search icon in the chat header. Tap, keyboard up, field focused.
- Empty field: the last eight searches (kept on the phone, never sent anywhere, cleared on lock), then
  chips: Files, Links, From me, From HQ, a period, and Starred and Open matters once those exist.
- Results appear from two letters, as you type, without flicker (old results stay until new ones land).
  The last word matches as a prefix.
- Grouped: Matters (summaries, topic level) first, then Messages. Each row shows the matched words
  marked, the date and who said it, where it was written (phone, web, Telegram), and a "folded" mark.
- Tap a result: the chat opens at that message, with a brief highlight. A pill says "Back to latest".
  Android Back returns to the results with the query intact. In that view, up and down arrows step
  through the other hits ("3 of 14"), like find in a page.
- Sending while viewing an old place jumps to the latest first, so a reply never lands out of sight.
- Private chats stay out unless unlocked, with one line saying so. Machine threads stay out.
- If HQ is unreachable, say so. No local fallback.

## Ranked plan

| # | Step | Effort | Collides with | Notes |
|---|------|--------|---------------|-------|
| 1 | Fix the search scope: owner's chats are the main thread plus old web chats, whatever app wrote the message. Filter on the thread, not the message | S (hours) | Nothing open | Ships alone. Test: a phone and a Telegram message in main are found; a guest Telegram thread is not |
| 2 | Better matching and payload: prefix on the last word, recency blend in the ranking, server-made snippets with a cap, one batched title and fold lookup, a `before` cursor for more | S-M (about a day with 1) | Web `ChatSearchResults` is inside the pane the cutover removes, so keep web edits to `threadSearchApi.ts` and the results component only | Response gets `snippet` and `recorded_via`; web uses the snippet |
| 3 | Android search screen: its own files (`SearchScreen.kt`, `HqClientSearch.kt`), as-you-type, filters, grouping, recent searches, empty-state chips | M (1.5 to 2 days) | The cutover removes `ChatsSheet` and the pill; the Android follow-up edits `ChatScreen`. I add the header icon only after the cutover merges | Recents are device-only and cleared on lock |
| 4 | Open at the place and back: Android window mode in `ChatViewModel` (load around a message, page newer, back to latest, send snaps to latest), web equivalent in the chat view for main, old-thread hits open in the existing read-only window | M-L (2 to 3 days, two clients) | `ChatViewModel` and `ChatView.tsx` are busy: the open-matters, reply-to, star and chat-marks work. Do this after those land | Streaming events are held while in a window |
| 5 | Step through hits ("3 of 14") | S | Rides on 4 | Optional if 4 feels enough |
| 6a | Meaning search over Matters for the owner's search (reuse `search_folds_by_meaning`), shown as "similar" | S (half a day) | None | No new storage |
| 6b | Meaning search over messages: embed in the background on the host, skip Private chats, skip messages under about 40 characters, int8 vectors in memory (50,000 messages is about 13 MB, a scan is tens of ms), fuse with keywords, run only when keywords give fewer than 5 hits or the owner taps "by meaning" | M-L (about 2 days plus an eval) | Needs a new table and a background worker | Gate: ten things the owner really lost, run both ways. Ship only if meaning finds ones keywords miss |

Order: 1 and 2 now (no UI collisions), 3 when the cutover merges, 4 and 5 after the Android follow-up,
6a with 3, 6b only if the eval says so.

## Honest limits

- Potion-base-8M is a static model. It is good at "which topic was this", weak at exact numbers and
  names, and English only. Keywords stay primary. Other languages and voice remain parked.
- Folded messages are searched in their original text (`chat_fts` is over `chat_messages`), so
  folding never hides anything from search. The row says it was folded.
- Embeddings of Private chats would leak part of their content, so they are never made, and are deleted
  if a chat becomes Private.

## Decisions for the owner

1. Is "on HQ's machine, nothing on the phone" the right reading of on-device? (Recommended: yes.)
2. Old threads: keep them in results, labelled with their title, opened read-only, until the digest and
   delete decision. Since the cutover drops every list, this is their only door. (Recommended: yes.)
3. Off the record messages, once they exist: findable in your own search, never embedded, never recalled
   by the model. (Recommended: yes.)
4. Go on steps 1 and 2 now?
