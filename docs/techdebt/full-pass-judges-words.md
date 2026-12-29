# A full pass judges commands from their words

**Reason skipped:** holding these needs the computer to run a pass's commands in their own process group with their own network and credential rules, which is its own change.
**Date:** 2026-12-29
**Where:** `crates/hq-tools/src/full_pass/rules.rs`, `crates/hq-host/src/pane.rs`

The pass decides what still asks from the words of a command or a
typed line. A script written to a file first, or a program that detaches from its terminal, is not
seen, and the latter outlives the pass's time limit and Stop everything.

A real wall would need the host to run a pass's commands in their own process group or cgroup, and
to kill that whole group when the limit ends, with money, messages and merges held by network and
credential rules rather than by words. Worth doing before a pass is given to an agent the owner
trusts less than themself.
