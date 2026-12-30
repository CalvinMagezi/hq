# The coder on another computer has a fixed cap, a hand-given folder and a home it can write

**Reason skipped:** the first version keeps to what HQ already had: its builds-and-tests wall and
two arguments on the session start.
**Date:** 2026-12-30
**Where:** `crates/hq-agent/src/computer_coder/hub.rs`, `crates/hq-host/src/coder_jobs.rs`

- The limits (100 calls and 3 million tokens a run, 8 million a day) cannot be changed in settings.
- `folder` must be the path of an existing clone. HQ does not find or make one.
- Commands can change files in the computer's home folder outside the worktree. A wall that writes
  only in the worktree would also need to let toolchains write their caches.
- A worktree left by a host that restarted mid-run is not removed.

**Remove when:** each line above is fixed or decided against.
