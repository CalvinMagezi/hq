# Lock-screen answers leave out helper questions, covered grants and a live count

**Reason skipped:** each one needs a decision or a measurement that a device-free slice cannot make, and all three fail safe (the ask waits for an unlock).
**Date:** 2026-12-20
**Where:** `crates/hq-web/src/notice_words.rs` (`lock.allow`), `apps/android/app/src/main/kotlin/example/hq/spike/AlertPoster.kt` (`lockAllowed`, `postLockSummary`)
**Remove when:** the owner has run the lock-screen checks on the A32 and asked for more.

- A helper's command question (tier R1) shows no Allow on a locked phone, because its command is not on the notice and `lock.allow` is false for every dialog. The walk-away charter is the way to stop those asks, not a blind lock-screen tap.
- A sandbox grant that reaches the owner is by definition one no rule, profile or charter covered, so it carries no button. Covered grants are approved without a card (`sandbox_request.rs`), so the brief's "covered sandbox grants" need no lock-screen button.
- The "N waiting" notice does not follow answers given elsewhere: its count is the number that arrived together, and it goes after 30 minutes or when the phone is unlocked. Asks that arrive after it get their own notices. Allow low risk covers this phone's HQ only, not the owner's server HQ.
