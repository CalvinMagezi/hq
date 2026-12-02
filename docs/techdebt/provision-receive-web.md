# Model access handed over in person cannot be received on the web setup screen

**Reason skipped:** the phone app receives model access from its first-run screen (`provision_receive` on the `hq bridge run` loop). The web setup screen was left for its own change: it needs a way to show six digits during setup, and a browser cannot scan the code without a camera page of its own.
**Date:** 2026-12-02
**Where:** `crates/hq-cli/src/commands/provision.rs`, `crates/hq-cli/src/commands/bridge_provision.rs`, `apps/hq-web/src/routes/setup*`
**Remove when:** the web setup screen can take a `provision` link and show the six digits, with the key tested and stored as `hq provision receive` does.

Until then, someone setting up HQ on a computer runs `hq provision receive` there.
