# Typed machine verbs, job-card placement and remote folders are not placed

**Reason skipped:** the walk-away brief's B3 slice built the placement score for starts that name no computer. Three neighbours were left on purpose: the verbs edit `hq-host` `server.rs`, which the walk-away and charter work was editing at the same time; a card or an epic must keep the computer it began on; and a remote folder cannot be checked from here.
**Date:** 2026-12-20
**Where:** `crates/hq-tools/src/harness_session/placement.rs`, `crates/hq-tools/src/harness_session/placement_apply.rs`, `crates/hq-host/src/server.rs`

- **`host.service`, `host.power`, `host.proc`, `host.transfer`** (M4 rest) are not built. Each is a new request kind in `hq-host` and the gate allowlist, plus a risk class governance reads. Build them one verb per pull request once the walk-away mode has merged. `host.clean` belongs to the disk-target work.
- **Job cards and pipeline epics pick their computer once**, when the card or scope is made, and keep it (a review and a fix go back to the builder's computer). Placement decides only starts that name no computer. Choosing when a card is made would reuse `placement_apply::decide`.
- **A start in a folder moves only where it cannot make a new folder-approval card.** The default computer, a computer the owner named in `agent_host.placement.repo_hosts`, or one that answers `dir_exists` (only the machine HQ runs on can) are taken. A remote computer that does hold the folder is not chosen until the owner names it.
