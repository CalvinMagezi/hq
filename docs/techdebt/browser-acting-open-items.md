# Browser acting: soft spots left on purpose

**Reason skipped:** each item below is a known, narrow gap in the acting slice, found in review and not worth blocking it on.
**Date:** 2026-12-18
**Where:** `crates/hq-host/src/browser_approval.rs`, `crates/hq-tools/src/browser.rs`, `packages/chrome-extension/`
**Remove when:** each item is fixed as written in its own line.

Filed here so they are not lost:

- **A hub-signed approval is not tied to one host.** From another computer the hub signs with its gate key for that host, and the host accepts any listed key. If the owner lists the same hub key on two computers (the default is one key per host name, `hq host gate-key <name>`), an approval minted for one could be replayed on the other inside its two minutes, if the profile, tab and origin in it also match. Fix: have the host hand out a one-use challenge and sign it into the approval.
- **A listed gate key can mint approvals.** Any key in `gate_authorized_keys` can sign one, as it can already `agent.spawn` and `host.exec`, so a hub that is taken over already owns that computer; the card protects against a model and a page, not against the hub's own key. The key's `from=` source limit is checked when it logs in to the gate, not when its signature is checked, so a stolen key can mint tokens offline and send them by any path that reaches the host API. A separate list of keys allowed to sign approvals would narrow both.
- **A hub-signed approval needs the two clocks within five seconds.** `issued` is the hub's clock; the host refuses one from further ahead, and one that expired by its own clock. The same clock makes the restart check soft by up to five seconds: with the hub that far ahead, an approval spent just before a host restart could pass once more just after it. A challenge the host issues (see the first item) removes both.
- **A host reached over ssh has no gate key.** Acting there is refused up front with the setup it needs; reading works.
- **Not run on two real computers.** The signing and the checking are tested with real signatures in one process and through the gate's allow list; a phone-hub to Mac run is for the owner's Mac.
- **An upload can still go to a swapped input in the instant between the marker check and `DOM.setFileInputFiles`.** The marker is checked before and after, and refused unless exactly one input holds it, but a page script that moves the attribute inside that window is only caught afterwards.
- **Trusted click checks are a look, not a lock.** `covered` is read once in `locate`, and the debugger then sends move, press and release as separate calls, so a page that reacts to the move can still put another element under the pointer. The upload node is chosen by `DOM.performSearch` and the marker is verified separately, so a page that flips the marker between two inputs at the right moment can still win; the second check reports it afterwards. Fix for both: resolve the node from the verified element and re-hit-test after the move.
- **A session proof is not bound to the call's parameters.** For tier 1 (`act` under a live grant) there is no card, so a proof captured from the host socket lets its holder send other steps for up to five minutes. Binding the params digest into tier 1 proofs closes it.
- **Approval issue and host start are compared in whole seconds**, so an approval minted and spent in the same second as a restart could be spent twice. Milliseconds would remove it.
