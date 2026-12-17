# The job card does not list an epic's slices

**Reason skipped:** the one yes that lets helpers run is the job card, and its text is built from the card's own fields only (`job_card::describe` has no database and never uses the model's words). Putting the slices on it means reading the epic from the database inside the approval layer, which is a change to the owner-attestation path and belongs in its own reviewed PR. For now the chat shows the plan table from `epic_plan` in its own message, then asks for the card.
**Date:** 2026-12-18
**Where:** `crates/hq-tools/src/job_card.rs` (`describe`), `crates/hq-tools/src/epic_plan.rs`
**Remove when:** `job_card start` takes an `epic` id and its card lists that epic's slices, read from HQ's records at approval time.

`epic_plan` itself starts nothing and refuses a tainted chat, a helper and a connector, so the plan cannot steer helpers on its own.
