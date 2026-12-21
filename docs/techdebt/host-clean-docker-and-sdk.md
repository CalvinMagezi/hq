# `host_clean` does not know Docker images or Android SDK caches

**Reason skipped:** sizing and pruning Docker needs its own command (`docker system df`, `docker image prune`), and `host.clean_*` runs no command at all by design: it walks a fixed list of folders. Android SDK and emulator images sit in folders the owner chose and are often wanted. Neither was in the first slice, and the disk drill needs build folders first.
**Date:** 2026-12-20
**Where:** `crates/hq-host/src/clean/mod.rs` (`cache_places`), `crates/hq-core/src/machine_clean.rs` (`CACHE_NAMES`)
**Remove when:** a typed, fixed-argument Docker reader exists (dangling images and build cache only, never volumes or running containers), or the owner says Docker is where the space goes.

On a Mac that runs containers, Docker's disk image can be the biggest single thing. Until then `host_clean look` lists it as nothing and the Needs you line says the space is "held by something HQ does not manage".
