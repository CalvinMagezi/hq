# A worker's owns claim is written only where HQ and the folder share a machine

**Reason skipped:** workstream T7 (ownership and integration) made `owns` write the advisory space
claim through `hq_host::space_claims`, which is a file in the desktop app's presence folder. A hub
on another machine than the folder (the phone hub with the Mac host) cannot see that folder, so it
writes no claim; the start-time refusal and the turn-record flag still apply there.
**Date:** 2026-12-19
**Where:** `crates/hq-tools/src/harness_session/owns_claim.rs`
**Remove when:** the host takes a `space.claim` call, so the claim is written beside the pane that
reads it, and the same call withdraws it when the worker ends.

Also left:

- A pane only reads a claim through the `hq space` hooks, so a helper without them is warned by its
  prompt and by the turn-record flag, not at the edit.
- The flag charges a session only with files its own edit tools reported. Git cannot say who changed
  a file in a folder two sessions share, so a shell-made change inside a worker's paths is not
  charged to the session.
