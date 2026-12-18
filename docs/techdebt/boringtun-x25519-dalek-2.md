# boringtun 0.7.1 keeps one copy of curve25519-dalek 4.1.3 in the lock

**Reason skipped:** the only crate left on curve25519-dalek 4.x is x25519-dalek 2, pulled in by
`boringtun` 0.7.1, which `hq-tunnel` (the phone's WireGuard peer) uses. Upstream `boringtun`
(master as of 2026-12-18) still requires `x25519-dalek ^2.0.1` and `rand_core 0.6`, so a bump needs a
fork of a WireGuard implementation that nobody can test on the phone from here. The advisory
(RUSTSEC-2026-0620, wrong result in the AVX-512 backend) applies only to builds made with a nightly
compiler; HQ builds with stable.
**Date:** 2026-12-18
**Where:** `crates/hq-tunnel/Cargo.toml` (`boringtun = "=0.7.1"`), `deny.toml` and `.cargo/audit.toml`
(`RUSTSEC-2026-0620`)
**Remove when:** `boringtun` releases on `x25519-dalek` 3 (curve25519-dalek 5). Then drop both
ignores; `cargo deny check` will say the advisory was not encountered if it is already gone.

`ed25519-dalek` (hq-gate, hq-update, hq-desktop) and `hq-net` moved to the 3.x and 5.x line on
2026-12-18, so nothing else holds 4.1.3.
