# The pulse wraps once per change; it does not keep a charter's work going

**Reason skipped:** the brief lets a charter make the wrap turn a `continue` turn (up to 3 without progress, using lane allowances). Charters are a separate workstream, so a wrap turn only writes the next step and asks or stays quiet; it never starts new work by itself.
**Date:** 2026-12-19
**Where:** `crates/hq-web/src/pulse.rs` (`wrap_prompt`), `crates/hq-core/src/pulse.rs` (`MAX_WRAPS`, `Episode.progress_hash`)
**Remove when:** the charter record exists and the planner can return a `Continue` action for it.
