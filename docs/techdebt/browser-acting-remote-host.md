# Browser acting works only on the computer HQ runs on

**Reason skipped:** an owner approval is an HMAC under the install's approval key (`hq_core::approval_key`). A remote host has its own key, so it cannot check one signed by the computer HQ runs on. Sharing the key would let any host forge approvals for the others, so the tool refuses `grant`, `act` and `act_batch` for a remote host before the owner is asked.
**Date:** 2026-12-18
**Where:** `crates/hq-tools/src/browser.rs` (`acting_here_only`), `crates/hq-host/src/browser_approval.rs`
**Remove when:** a remote host can verify an approval without holding the hub's secret, for example an Ed25519 signature by the hub's gate identity key that the host checks against `gate_authorized_keys`, with the host's own HMAC path kept for its local tool.

Reading (`profiles`, `tabs`, `look`, `changes`, `screenshot`, `console_errors`, `network_errors`) and tab management still work on any host. When the hub is a phone and Chrome is on a Mac, this means HQ chat can see the owner's tabs but not click in them until the signing change lands.

Also open and filed here so they are not lost:

- **Stop everything does not end browser grants.** `hq-web`'s stop-everything takes back computer permissions, but a live browser grant (30 minutes, in the host's memory) is only ended by a `browser.revoke` from its own session or `browser.revoke_all`. Wire `revoke_all` into the stop step for every connected host.
- **An upload can still go to a swapped input in the instant between the marker check and `DOM.setFileInputFiles`.** The marker is checked before and after, and refused unless exactly one input holds it, but a page script that moves the attribute inside that window is only caught afterwards.
