# The app lock guards search, the Shelf and the message window, not every read of a Private chat

**Reason skipped:** the first cut closes the new risk the plan named (search reaching Private chats on a lost phone) and keeps a running reply from breaking when an unlock idles out. Gating every read needs the chat socket and the messages page to learn the unlock too.
**Date:** 2026-12-02
**Where:** `crates/hq-web/src/threads_api.rs` (`get_thread_messages_handler`), `crates/hq-web/src/ws.rs`, `apps/hq-web/src/lib/swCache.ts`
**Remove when:** a Private chat's messages, its live replies and its offline copy are refused or withheld without a live unlock.

What the lock does not cover yet:

- `GET /api/threads/{id}/messages` still serves a Private chat to anyone holding the web token. The app's lock screen covers it in the app; a copied token bypasses it.
- The chat list still shows a Private chat's title and last-message preview behind the lock screen (the screen is opaque, so a person holding the phone sees neither).
- The web service worker keeps an offline copy of `/api/threads/{id}/messages`, Private chats included.
- A forgotten PIN can be cleared only with `hq lock clear` on the machine HQ runs on. On a phone that runs HQ itself there is no shell, so the only way back is clearing the app's data. A reset through the phone's own screen lock (where it has one) would close this.
