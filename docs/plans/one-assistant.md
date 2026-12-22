# HQ as one assistant: phased plan

One long chat per person across web, phone, desktop, Telegram and Discord, that fixes two things
the owner named: finding what was said, and running several jobs without approval spam. The work is
ordered by which fault it fixes first. Cleanup comes last.

## Decided

- One main thread per person across every surface. No rooms, and no New chat, `/new`, `/reset`,
  `/clear` or `/topic`; rewind and "off the record" replace them.
- Many streams at once, no fixed cap, each showing what it is reading. The limits are review capacity
  and spend.
- Taint is scoped to what is in the model's view, after a security review. App lock ships with search.
- Family and guest channels and the Full, Lite and Mobile profiles retire. Old threads are archived
  in an encrypted bundle.

## The five faults

| # | What the owner experiences | Likely cause | Fixed in |
|---|---|---|---|
| 1 | Cannot remember which chat holds a topic | Many threads; the title is the only handle | Phase 1 |
| 2 | Searching is hard | Search finds chats, not messages | Phase 1 |
| 3 | A second request collides with a running reply | One reply per thread, second message refused | Phase 2 |
| 4 | HQ forgets the earlier task when pushed down a new one (hypothesis) | The fold is by date, so one block mixes topics | Phase 3 |
| 5 | Approval spam | Taint never clears (hypothesis), so outbound fetches ask forever | Phase 0 and 2 |

## Phases and gates

| Phase | What | Gate |
|---|---|---|
| 0 | Measure: approval census, fold recall test with interleaved topics, usage tally, draft the approval rule | Written numbers and one class of approval named as the biggest source |
| 1 | Find things: search that lands on the message, taint scoped to the model's view, the main thread, open matters sheet, shelf, app lock and private zones, reply-to and off the record | Ten remembered things each found in two taps or fewer; a week without wanting New chat |
| 2 | Several things at once: queue with acknowledgement, short foreground, streams, working view, approval rule, park and stop | Two jobs and three side questions in one thread with nothing rejected or lost; approval taps down |
| 3 | Recall by matter (strands) and the attention view. Starts only if Phase 0 shows interleaved topics are lost | Strand recall beats the Phase 0 baseline; wrong-strand answers near zero |
| 4 | Retire what no longer fits: inventory, New chat and the reset commands, archive old threads, family and guest, profiles | Last, because removing New chat before its replacements exist removes the escape hatch |

One guard on the approval rule: a stream whose view holds untrusted content never inherits a grant for
outward actions. That ties the rule to the taint change in Phase 1.

## Status

| Item | State |
|---|---|
| Phase 1: search that lands on the message | Done: `GET /api/threads/search`, `GET /api/threads/{id}/window`, results in the chat list, a read-only sheet that opens a result at its place |
| Phase 2: queue with acknowledgement | Done on the web: plain text sent during a reply waits in the outbox and goes out when the reply ends. The phone's composer has the same outbox (#770) |
| Phase 1: search while typing | Done on the server and web: the owner's search covers the whole main chat whichever app wrote each message (it used to match only messages recorded as `web`), the last word matches as a prefix, recent messages rank a little higher, results carry a marked snippet instead of the whole message. Plan for the phone, jump-to-message and meaning search: `docs/plans/single-chat-search.md` |
| Phase 1: search filters and the Shelf | Done: search narrows to files, links and a time period; a Shelf sheet lists files HQ made, files you shared and links, as a view over the messages. Starred messages joined it as Saved |
| Phase 1: app lock and private zones | Done: one PIN (`/api/lock`, `hq lock`), asked on open and after 5 minutes away on the web and in the Android app. With a PIN set, every route of a Private chat, the chat socket, search, the Shelf and the message window need a live unlock, checked by the server; no copy is kept offline; with no PIN they are not searched. A forgotten PIN is reset on the phone that set it through its own screen lock (`/api/lock/reset`). The model's own chat search never reads them. Gaps: `docs/techdebt/app-lock-reading-gaps.md` |
| Phase 0: approval census | `hq approvals census` reads the approval records. Since migration 165 each request also records why it asked (tool policy, or taint alone) and whether the chat was tainted, so the taint share is exact for new requests. Older rows are counted but have no reason |
| Phase 0: fold recall test | Not run. Needs a real model: `cargo test -p hq-agent --test fold_recall -- --ignored` |
| Phase 0: usage tally | Needs a week of the owner's real use |
| Phase 1: taint scoped to the model's view | Not started. Needs the security review and the two-way test first, and must land before the threads merge |
| Phase 1: the main thread | Done in two parts. Part 1 (#778): migration 167 adds `chat_messages.recorded_via` and one `main` thread (made on first use, never Private or archived), retypes `hq_ask`-only threads as `machine` (out of the list, search and the Shelf); web, Android and desktop open the main thread; old threads are untouched and still listed and searched. Part 2: the paired owner's private Telegram chat and their Discord DMs append to the main thread and read its blocks and recent messages; relay replies there are stamped with their turn's taint. Guests, groups and the family channel keep their own threads. Gap: `docs/techdebt/relay-reset-and-new-do-not-clear-main.md`; the web and the relays build the history with one function, `hq_agent::fold::history_from` |
| Phase 1: one chat on screen | Done in the apps: the web has no chats list, back button or New chat, and the phone has no chat name pill, All chats or New chat. `/clear` and `/topic` are told they are gone. Search (and the Shelf, on the web) is the way to anything earlier, and Open chat on a result shows that chat with a bar back to the main one. Old threads are untouched. The Telegram, Discord and terminal `/new`, `/reset` and `/focus` commands are gone too (they only cleared a relay's own short window). The Android chats sheet, pins and archive code were removed once the cutover had run (2026-12-05). |
| Phase 1: open matters, reply-to, star and off the record | Done on the server, the web and Android (the phone has no Shelf: its Vault home has an Open matters row and a Starred messages page instead). Migration 168 adds `reply_to`, `starred_at` and `off_record` to `chat_messages`, all set by the server from the owner's app. Open matters is `Notebooks/Open matters.md`, rebuilt after each fold from the blocks' `Open objectives:` lines with no model call (`hq_agent::fold::open_matters`; gap: `docs/techdebt/open-matters-closing.md`). Starred messages are the Shelf's Saved list. Off the record, as the owner confirmed: the stretch stays in the model's view until the owner sends an ordinary message, and is never folded, learned from, used to look memories up, searched, shelved or restored; an edit of such a message stays off the record |
| Phase 4: inventory | Done, read-only: `docs/plans/one-assistant-phase4-inventory.md`. It adds five decisions, the sharpest being that Telegram's allowed chats default to guest |
| Phase 4: family and guest | Done (2026-12-06): Telegram and Discord answer the owner only. Telegram's allowed chats are dropped, not made owners. The family channel and its confirm flow, `telegram_guest`, `DisclosureScope`, the scoped vault and task wrappers and the guest refusals in tools are gone; config keys for them still load and do nothing. Profiles (Lite) are untouched |
| Everything else | Not started. Profiles still wait on the Lite decision (a machine the owner does not control) and old threads stay searchable until a digest is pulled |

## Where this plan is most likely wrong

1. Archiving old threads fights the main complaint: they become unsearchable while they hold what the
   owner wants to find. Keep the reversible hide, and run a one-time digest before the final delete.
2. One searchable thread is one large target. Decide per client whether any work must stay out of it.
3. Fewer approvals can hide the ones that matter, or be exploited by a web page. A stream with
   untrusted content in view gets no standing grant.
4. Dictated messages are messy, so full-text search alone is not enough on a phone.
5. The working view can turn into wallpaper. Show change, and judge success by redirects that worked.

All the gate numbers come from one user: a pass means "works for this owner", not "works for anyone".
