# The 150 ms recall budget has not been measured on a phone

**Reason skipped:** the change that set one deadline for memory recall was built and timed on a 4 core cloud x86 machine. No phone was available to it.
**Date:** 2027-01-02
**Where:** `crates/hq-agent/src/native_hq/recall.rs` (`BUDGET`, `EMBED_BUDGET`, `WORDS_RESERVE`, `MEANING_MARGIN`), `crates/hq-memory/tests/recall_latency.rs`
**Remove when:** recall has been timed on the phone HQ runs on, cold and busy, and the four budgets are confirmed or changed to match.

If the phone is slower than the budget allows, recall stays silent for that message and the reply goes out without what HQ remembers. `hq memory recall-report` shows how often the search timed out.
