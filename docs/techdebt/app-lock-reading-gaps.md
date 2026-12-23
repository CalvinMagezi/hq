# What the app lock still leaves open

**Reason skipped:** the lock now guards every read of a Private chat that HQ serves (its routes, the chat socket, search, the Shelf, the message window) and keeps no copy of one on the device. What is left is either not a Private chat's content or depends on the phone itself.
**Date:** 2026-12-02
**Where:** `crates/hq-web/src/app_lock_gate.rs`, `crates/hq-web/src/app_lock_reset.rs`, `apps/android/app/src/main/kotlin/example/hq/spike/data/ResetKey.kt`
**Remove when:** the items below are closed or accepted as the design.

- The chat list route (`GET /api/threads`) still returns a Private chat's title. Its last-message preview is left out once a PIN is set, and the app's lock screen is opaque, but a copied web token reads the titles.
- A phone with no screen lock gets no reset key, so a PIN forgotten there can be cleared only with `hq lock clear` (or by clearing the app's data on a phone that runs HQ). Settings says so when the PIN is set.
- A reset key belongs to the phone that last set the PIN. Setting the PIN from the web keeps that phone's key; setting it from a second phone moves the key there.
- On Android, a message waiting to be sent (the outbox from #770) is kept in a file on the phone until it goes, Private chat or not. It is only what the owner typed and is not shown behind the lock, but it is on the disk. A message refused because the app is locked stays there with HQ's reason until the owner unlocks and taps Try again.
