# HQ's coder on another computer has not run on real devices or with a real model

**Reason skipped:** it was built and tested in a container, with the real host, worker and sandbox
(bubblewrap) on one machine and a scripted model.
**Date:** 2026-12-30
**Where:** `crates/hq-agent/src/computer_coder/`, `crates/hq-host/src/coder_jobs.rs`

Not checked: a phone driving a computer over the bridge or SSH, a real model, macOS's sandbox, a
real project build behind the wall.

**Remove when:** one session has run from the phone on a Mac and on a Linux computer and ended in a
reviewed pull request.
