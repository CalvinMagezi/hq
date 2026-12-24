# The canvas does not use brand kits yet

**Reason skipped:** brand kits for documents were still in an open pull request; drawing with them now would have collided.
**Date:** 2026-12-24
**Where:** `crates/hq-canvas/src/theme.rs`, `crates/hq-tools-canvas/src/write.rs`

A board takes an `accent` colour and light or dark only. A brand kit's colours, logo and font
should apply with one word, as they do for Word and PDF export.
