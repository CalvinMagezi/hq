# The test browser's bad networks are approximations

**Reason skipped:** enough to find what breaks on a poor connection; exact shaping needs a proxy
that reads inside TLS, or the browser engine doing its own shaping.
**Date:** 2026-12-26
**Where:** `crates/hq-host/src/e2e_lanes/link.cjs`, `crates/hq-host/src/e2e_lanes/chromium_worker.cjs`
**Remove when:** the engine shapes and replays its own network, and these runs use it.

- `flaky` fails every fourth request the page makes. Pages that load files in parallel may lose
  different ones on two runs. A service worker's own requests are dropped only if the browser driver
  shows them to the worker's filter.
- The browser keeps no HTTP cache while the worker filters its requests, so `data_kb` counts every
  load as a first visit and a run of several pages can go over a limit a real phone would keep to.
- Speeds are applied to bytes at the door, so there is no packet loss, jitter or connection setup
  cost beyond one round trip. WebRTC and QUIC are off in lanes.
- `data_kb` counts HTTP and TLS bytes through the door, not TCP or radio overhead, so a phone's own
  meter will read higher.
- Offline, slow and dropping runs have been tried only on Linux with a local site, not on a Mac.
- An `ekyuma` run shapes its own network (see `docs/techdebt/network-limits.md` in the Ekyuma repo).
  Its `data_kb` counts uncompressed HTTP without TLS, so the same pages give other numbers than on
  Chromium, and one limit does not fit both.
