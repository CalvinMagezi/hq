# Memory search is tuned for English only

**Reason skipped:** the owner chose English for the first version of query-aware recall. The memory index uses the same tokenizer as chat search (`porter unicode61 remove_diacritics 2`), whose stemmer is English. Luganda and Swahili words are matched whole, so a different prefix form of the same word is a miss, and the local embedder (`potion-base-8M`) has not been measured on either language.
**Date:** 2026-11-27
**Where:** `crates/hq-db/sql/154_memory_index.sql`, `crates/hq-db/src/memories_search.rs`, `crates/hq-memory/tests/fixtures/recall/`
**Remove when:** the recall eval has Luganda, Swahili and mixed-language cases reviewed by a native speaker, and the scores show whether a different tokenizer (for example trigram) or a multilingual embedding model is needed.

What already helps: the entities column is weighted above the summary, and names and places are the same in any language. The eval fixtures carry a `lang` field on every row, so adding a language is adding data, not code. Nothing here blocks other languages; it just has not been measured, so it is not claimed.

## Where Swahili stands (measured, 2026-11-28)

A first Swahili slice (11 fictional memories, 18 cases, `corpus_sw.jsonl` and `cases_sw.jsonl`) is in the eval, scored in a world that also holds the English memories. It is a measurement and a safety gate, not a quality claim: **the sentences were written without a native speaker and need review before anyone trusts the numbers.**

- Added: common Swahili question words, particles, greetings and times of day to the silence lists, so "Habari za asubuhi" and "Asante sana" bring up nothing and filler like "ya", "wa", "na" no longer dilutes how much of a question a memory covers. Keyword recall@3 on the slice went from 73% to 82% (positives 67% to 89%). No quiet turn speaks and no guest sees a memory.
- Still missing: Swahili verbs change by prefix and suffix ("huleta" and "huletwa"), which the English stemmer does not follow, and a short follow-up ("na sukari?") is pulled toward the earlier question's words. Fixing either on a fixture this small, written without review, would be fitting to the test, so they are left.
- Luganda and mixed Swahili and English sentences are not measured at all.
