# Memory consolidation has no route that stays on the device

**Reason skipped:** the change that made it opt-in was about stopping saved notes from leaving the machine by default. Writing a local route is a separate piece of work with its own quality question, and nothing else depends on the summaries.
**Date:** 2026-12-03
**Where:** `crates/hq-daemon/src/memory.rs` (`run_memory_cycle`, the `dream` alias), `crates/hq-memory/src/consolidator.rs`, `crates/hq-llm/src/router/builder.rs` (`ALIAS_ROUTES`)
**Remove when:** turning consolidation on can no longer send a saved note to a cloud provider, or the feature is deleted.

When it is on, `run_memory_cycle` hands the router the `dream` alias. The router's `dream` routes are Cerebras, Groq, OpenRouter, OpenAI and DeepSeek, tried by score, so with any of those keys set a note leaves the device. An Ollama route is added to the pool only when `instance.features.local_ollama` is set, and it is a candidate beside the cloud ones, not a fence around them: a failed local call can fall through to a cloud one.

What a local path would take:

1. A "local only" mode for the cycle: a provider list that holds only the Ollama route (or a `backends:` entry that is local), so a failure ends the cycle instead of falling through. `LlmRouter::from_env_local_only_with_aliases` already builds a router like that for `local_only`; the cycle would use it when the owner picks "on this device".
2. A check that a model is present before the cycle starts, as `local_embed::is_ready` does for embeddings, so it never pulls a download.
3. A measurement. The prompts (`consolidate_cluster`, `synthesize_clusters`, `chain_insights`) were written against a 70B model. A small local model may write worse or ignore the format that `prepare_insight_note` expects. Score it with a fixed set of notes and read the summaries before trusting it, as `extraction_eval.rs` does for the extractor.
4. A third choice in Settings (off, on this device, with a cloud model) in place of the single switch.

Until then the switch is off, and the honest answer to "is it safe to turn on" is: it sends up to 30 notes at a time to whichever provider has a key.
