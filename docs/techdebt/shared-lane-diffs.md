# A shared browser run shows the whole page after another agent has looked

**Reason skipped:** the engine keeps one "last look" per run, and giving each name its own needs a new request field and an Ekyuma release.
**Date:** 2026-12-27
**Where:** `crates/hq-host/src/e2e_lanes/share.rs`, `crates/hq-host/src/e2e_lanes.rs`
**Remove when:** the engine keeps a baseline per caller and the host passes the seat's name to it.

`changes` answers against the engine's last look. When another agent on the same run has looked
since, the host asks for the whole page instead and marks the reply `whole_page`, so nobody gets a
diff against a page they never saw. The cost is a longer reply when two agents take turns.
