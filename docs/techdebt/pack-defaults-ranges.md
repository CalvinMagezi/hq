# Pack defaults are checked for type only, and three more checks wait for the loader

**Reason skipped:** `hq-pack` is a leaf crate with no view of the owner's config, so it cannot range-check or cross-check a default. Nothing loads a pack yet, so none of this is reachable today.
**Date:** 2026-11-29
**Where:** `crates/hq-pack/src/validate.rs` (`check_defaults`), `crates/hq-pack/src/policy.rs`
**Remove when:** the loader (WS2 PR 2) range-checks each default it applies and the items below are done.

- `chat_turn_timeout_secs: 0` or `18446744073709551615` passes as a number. The loader needs a sane range before it reaches `hq-core`.
- `default_model` can point new chats at a cloud model on a local-only setup. Check it against the owner's configured backends.
- `Dockerfile.test` copies only `crates/`, so the `include_str!("../../../apps/strings/en.yaml")` in `hq-pack` breaks that image once `hq-core` depends on `hq-pack`. Copy `apps/strings/` too, or move the catalogue under `crates/`.
