# The test browser's bad networks are approximations

**Reason skipped:** enough to find what breaks on a poor connection; exact shaping needs a proxy
that reads inside TLS, or the browser engine doing its own shaping.
**Date:** 2026-12-26
**Where:** `crates/hq-host/src/e2e_lanes/link.cjs`, `crates/hq-host/src/e2e_lanes/chromium_worker.cjs`
**Remove when:** the engine shapes and replays its own network, and these runs use it.

- `flaky` fails every fourth request the page makes. Requests a service worker makes itself are not
  dropped, and pages that load files in parallel may lose different ones on two runs.
- Speeds are applied to bytes at the door, so there is no packet loss, jitter or connection setup
  cost beyond one round trip. WebRTC and QUIC are off in lanes.
- `data_kb` counts HTTP and TLS bytes through the door, not TCP or radio overhead, so a phone's own
  meter will read higher.
- Offline, slow and dropping runs have been tried only on Linux with a local site, not on a Mac.
