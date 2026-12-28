# Meet captions notes: one real call tried, and known gaps

**Reason skipped:** the gaps need more real use to judge.
**Date:** 2026-12-23
**Where:** `packages/chrome-extension/meet.js`, `crates/hq-tools/src/intake/captions.rs`
**Remove when:** each gap below is closed or accepted.

- The captions region, the caption blocks and the two buttons are found by label and shape. One
  real call read its lines and names; English only, and Meet can change the page without notice.
- A long line Meet draws again is dropped only when it comes back word for word.
- Whether captions are on is read from Meet's own button, then from the captions region. If Meet
  renames both, the badge can only say that nothing was heard.
- Lines that reach the computer after HQ has filed a meeting are dropped with the rest of its
  journal. That takes a computer that stayed quiet for 30 minutes and then spoke again.
- HQ in chat cannot see a finished meeting that still waits on the computer it was taken on. It can
  only be found once filed.
- When captions reach HQ first, Gemini's notes for the same meeting are merged into them and not
  filed. When Gemini's notes arrive first, only the transcript is kept beside them.
- Only a meeting whose title is about money is kept from a cloud model. Sums said in any other
  meeting reach the model the owner chats with, and the notes are then filed in the finance folder.
