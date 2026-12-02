# Model access handed over in person can be received only from the command line

**Reason skipped:** the first version of `hq provision` (docs/plans/person-spending-scope.md, "PR b") shipped the protocol and the two commands; the phone app's receive screen and a receive button on the web setup screen were left for their own changes.
**Date:** 2026-12-02
**Where:** `crates/hq-cli/src/commands/provision.rs`, `crates/hq-cli/src/commands/bridge_control.rs`, `apps/android/app/src/main/kotlin/example/hq/spike/ui/pairing/`, `apps/hq-web/src/routes/setup*`
**Remove when:** the phone app scans a `provision` code from first run (a `provision_receive` message in the bridge control loop calling `hq_bridge::provision::receive`), and the web setup screen can take one.

The people this is for are most likely to run HQ on a phone. Until then the person, or whoever helps them, runs `hq provision receive` on the computer that runs their HQ.
