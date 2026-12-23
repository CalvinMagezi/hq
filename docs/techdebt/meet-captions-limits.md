# Meet captions notes: page selectors unverified, and three known gaps

**Reason skipped:** built without a live Google Meet call to test against, and the gaps need real use to judge.
**Date:** 2026-12-23
**Where:** `packages/chrome-extension/meet.js`, `crates/hq-tools/src/intake/captions.rs`
**Remove when:** a real call has been captured end to end and each gap below is closed or accepted.

- The captions region, the caption blocks, the "Turn on captions" button and the "Leave call" button
  are found by label and shape taken from public write-ups, never from a live call. English only.
- When captions reach HQ first, Gemini's notes for the same meeting are merged into them and not
  filed. When Gemini's notes arrive first, only the transcript is kept beside them.
- Only a meeting whose title is about money is kept from a cloud model. Sums said in any other
  meeting reach the model the owner chats with, and the notes are then filed in the finance folder.
- The person is not told when a call was recorded but showed no captions at all; the badge on the
  page is the only warning.
