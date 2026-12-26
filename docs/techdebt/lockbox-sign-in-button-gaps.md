# The Lockbox's "Sign in" button: what it does not do yet

**Reason skipped:** the first version covers the screen and the browser the ask named; each of these is its own piece.
**Date:** 2026-12-26
**Where:** `crates/hq-tools/src/browser/owner_sign_in.rs`, `packages/chrome-extension/content.js`

- **Web and desktop only.** The phone's Lockbox page has no button. The phone can still answer the card.
- **No button in the extension.** The extension cannot ask HQ for anything, only answer it. A popup button
  would need a new road from the browser into HQ, which is a security decision of its own.
- **Sign-in runs are kept in memory** for 15 minutes. A restart of HQ while a card waits leaves the card up and
  nothing behind it: press Sign in again.
- **Finding the boxes reads what the page declares** (input types, `autocomplete`, button names in English).
  A sign-in built from plain `div`s, inside a frame from another site, or with a button named in another
  language is left to the owner or to chat.
