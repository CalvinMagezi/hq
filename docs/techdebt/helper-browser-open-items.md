# Lending the browser to a helper: what is left

**Reason skipped:** each item is a narrow limit that did not block lending a browser for testing.
**Date:** 2026-12-22
**Where:** `crates/hq-host/src/browser/lend.rs`, `crates/hq-tools/src/browser/helper.rs`, `packages/chrome-extension/`
**Remove when:** each item is fixed as written in its own line.

- A screenshot of a lent page shows whatever it embeds, including frames from sites that were not
  lent. `look` and `act` skip those frames; a screenshot cannot.
- A lend remembers the helper's tabs by Chrome tab id. After Chrome restarts, an old id could name
  another tab. It is still only readable on a lent site.
- There is no list of live lends in the app. `revoke` in the chat that made one, or Stop
  everything, ends it.
- Not run against a real Chrome: `crates/hq-cli/tests/browser_live.rs` does not cover a lend.
