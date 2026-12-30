# The Firefox build has not run on Android and is signed by hand

**Reason skipped:** no Android Firefox in the cloud session, and signing needs the owner's Mozilla
account. It was run in a desktop Firefox against the real bridge and link.
**Where:** `packages/chrome-extension/firefox/`, `packages/chrome-extension/tools/build-firefox.py`, `crates/hq-host/src/browser_link.rs`.
**Date:** 2026-12-30

- Not run on Firefox for Android: install from file, the popup, pairing, and whether HarmonyOS or
  Android keeps Firefox alive in the background long enough to be useful.
- Each version is uploaded and installed by hand, and CI neither lints nor runs the Firefox build.
  `web-ext lint` warns about the `chrome.debugger` calls it can never reach.
- Signed approvals for acting from a phone hub depend on the host's gate key, as with Chrome on a
  Mac; not tried against a Termux host.
- The host's "not connected" messages name Chrome.
