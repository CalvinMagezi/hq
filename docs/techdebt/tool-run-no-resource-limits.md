# A sandboxed self-made tool is bounded by time and output only, not by memory or CPU

**Reason skipped:** `setrlimit` needs a `pre_exec` hook, which is `unsafe`, and nothing else in `hq-host` uses `unsafe`. A time limit that kills the whole process group and a 64 KiB output cap bound a runaway tool, and the 50 MB scratch check bounds its disk before each run.
**Date:** 2026-12-04
**Where:** `crates/hq-host/src/tool_run.rs`, `crates/hq-host/src/exec.rs` (`supervise`)
**Remove when:** the host gains a safe way to set limits on a child (a `pre_exec`-free wrapper, or a cgroup or `launchd` limit).

A tool can fill memory for up to its time limit (30 seconds by default, 120 at most) and can write more than 50 MB into its scratch folder during one run. The next run refuses until the scratch folder is cleared (`host.tool_clear`).
