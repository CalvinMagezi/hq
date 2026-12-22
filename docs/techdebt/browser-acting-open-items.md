# Browser acting and sign-in: soft spots left on purpose

**Reason skipped:** each item below is a known, narrow gap, found in review or while building and not worth blocking the work on.
**Date:** 2026-12-22 (the acting items date from 2026-12-18)
**Where:** `crates/hq-host/src/browser_approval.rs`, `crates/hq-host/src/browser/`, `crates/hq-tools/src/browser.rs`, `packages/chrome-extension/`
**Remove when:** each item is fixed as written in its own line.

- **A listed gate key can mint approvals.** Any key in `gate_authorized_keys` can sign one, as it can already `agent.spawn` and `host.exec`, so a hub that is taken over already owns that computer; the card protects against a model and a page, not against the hub's own key. The key's `from=` source limit is checked when it logs in to the gate, not when its signature is checked. A separate list of keys allowed to sign approvals would narrow both.
- **A host reached over ssh has no gate key.** Acting there, signing in included, is refused up front with the setup it needs; reading works.
- **Not run on two real computers.** The signing and the checking are tested with real signatures in one process and through the gate's allow list; a phone-hub to Mac run is for the owner's Mac.
- **A trusted click is checked twice, not locked.** The control is looked at again after the pointer arrives, but press and release are still separate calls, so a page that rearranges itself on the press, or in the instant after the second look, can put something else under the pointer.
- **The list of filled fields lives in the page reader.** Reloading the extension (an update) loses it. A filled field the page later turned into plain text would then be read by `look`, after the ten minutes in which the host redacts the value anyway.
- **A login form that sends with GET puts the password in the page's address**, where `tabs` shows it once those ten minutes are over. Refusing such forms would also refuse the many script-driven forms that never set a method. No fix planned until a real site does it.
