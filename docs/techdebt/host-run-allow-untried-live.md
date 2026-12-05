# The command allow is only unit tested

**Reason skipped:** needs a real Mac host, a phone card and a model choosing commands, none of which a cloud session has.
**Date:** 2026-12-05
**Where:** `crates/hq-tools/src/host_run/class.rs`, `crates/hq-agent/src/governance/owner_approval.rs`, `crates/hq-db/src/owner_command_grants.rs`

Untried: tapping "Allow this kind here" on the phone, the shape list against what a model really types
(a `git commit` with a long message is refused as a shape and still asks), and `gh` found under a
launchd-started host (PR for helper PATH only unit tested). A shape that never matches in practice is
a card the owner keeps seeing; watch the log's class field for it.
