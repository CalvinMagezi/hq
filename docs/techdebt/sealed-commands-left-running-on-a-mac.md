# On a Mac only a sealed command's own group is ended with it

**Reason skipped:** on Linux the wall gives a sealed command a process space of its own, so all it started ends with it. macOS has nothing like that, and the host ends the command's process group. A program that leaves the group stays inside the wall (no network, no logins, only that project's files), but it can still change the project after HQ took the second picture and looked for settings left behind.
**Date:** 2026-12-24
**Where:** `crates/hq-host/src/exec.rs` (`supervise_with`), `crates/hq-host/src/planted.rs`
**Remove when:** the host can end every process a sealed command started on a Mac, for example by the sandbox it is in.
