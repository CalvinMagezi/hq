# Helper picture delivery has only run against a fake host

**Reason skipped:** cloud threads cannot reach the Mac, so no real Codex or Antigravity picture run was possible.
**Date:** 2026-12-17
**Where:** `crates/hq-tools-office/src/fanout.rs`, `crates/hq-host/src/files.rs` (`agent.image`)
**Remove when:** one real helper has made a picture and `office_part picture` filled a slot on the Mac.

`office_part picture` (parts and slots, `docs/suite/PARTS.md`) is tested with a fake picture source and the
host call `agent.image` is tested on its own, but no real Codex or Antigravity run has made a picture and
handed it over. Public sources say Codex CLI makes images through its `$imagegen` skill with no API key, in
`codex exec`, writing to `~/.codex/generated_images/` (so the helper must copy the file into its working
folder first), and that the Antigravity agent can call Nano Banana Pro for image steps. Where Antigravity
saves the file and whether `agy` can do it headless is not documented.

To close it: on the Mac, with a host built from this change, open a two-part deck with one picture slot, start
one Codex helper and one Antigravity helper on it with the `helper_brief` from `office_part plan`, and watch
whether each reaches `office_part picture` and the slot fills. Also confirm a helper's sandbox lets it read
the generator's output folder (it may need a `sandbox_request`). An older host answers `agent.image` with
`unsupported`, which the tool reports as an update needed.
