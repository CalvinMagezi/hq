# Only Gradle gets a home inside the helper's worktree

**Reason skipped:** the observed fault was Gradle, and the mechanism (`autonomy::gradle_launch_env`) was built and checked for it alone. Cargo, npm, bun, pip and the Android SDK still rely on the starter profiles (`mobile-dev`, `rust-build`, `node-build`, `python-build`) and on `sandbox_request` when a tool writes outside them.
**Also open:** why a helper restarted for a grant came back without HQ's tools on the Mac is not proven. The code paths that drop them silently (no call-back address at that moment, a host too old to carry them) now show up as `hq_tools_gap` and a retry, but the real cause on that Mac was not read from its host log.
**Date:** 2026-12-19
**Where:** `crates/hq-tools/src/harness_session/autonomy.rs`, `launch.rs` (`mcp_gap`), `sandbox_request.rs` (`restart`)
**Remove when:** a second toolchain fails the same way and gets a line beside `gradle_launch_env`, and a real Mac restart has been read end to end.
