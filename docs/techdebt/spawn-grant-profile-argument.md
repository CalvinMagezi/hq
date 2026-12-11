# harness_session_spawn has no explicit grant_profile argument

**Reason skipped:** a repository's standing rules (including an `allow_starter` answer) are already
read into every new session's launch by `launch_delta`, so the auto-detected path covers the case
the owner opted into. An explicit argument would let a model-written spawn bind an access profile,
which `bind_profile` documents as owner-only; doing it safely needs the caller's runtime identity
checked in the spawn path, which is a bigger change than this one.
**Date:** 2026-12-10
**Where:** `crates/hq-tools/src/harness_session/tools/spawn.rs`, `crates/hq-tools/src/harness_session/sandbox_request.rs` (`launch_delta`)

Fix: accept `grant_profile` only from the owner's own chat (`CwdBound::Any`, no `_hq_caller_session`)
or when the repository already holds an owner-made `starter <name>` rule, bind it after the
registry row exists and before the launch request is built, and fall back to `starter_profile` in
`launch_delta` for a bound starter name.
