# The ChatGPT plan still drops reasoning between tool steps

**Reason skipped:** the ask was about Copilot, and the plan's route could not be tried.
**Date:** 2026-12-29
**Where:** `crates/hq-llm/src/chatgpt/provider.rs`

The Responses wire keeps a model's reasoning from one tool step to the next
(`crates/hq-llm/src/reasoning_replay.rs`), but the ChatGPT plan provider does not call it: its
request builder is shared, its transport is not, and its route was never tried with the fields.

To close it: call `reasoning_replay::restore` in `chatgpt/provider.rs`, decode with
`StreamState::keeping`, and give its `post` the same "send again without them" path on a 400 as
`openai_compat/transport.rs` has.
