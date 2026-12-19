# The hq-edge repository cache is not what `hq-edge` clones through yet

**Reason skipped:** the cache needs a credential-carrying clone URL (a GitHub App installation token for private repositories), and `github_clone` already owns that, with its hardened tarball fetch. Replacing the fetch inside the same change as the cache itself was too much to review at once.
**Date:** 2026-12-16
**Where:** `crates/hq-tools/src/harness_session/edge/mirror.rs` (behind the `edge-cache` feature of `hq-tools`, off by default so `gix` is not in every build), `crates/hq-tools/src/github/edge.rs`
**Remove when:** the `edge-cache` feature is on by default and `Live::clone_repo` gets its checkout from `RepoCache::ensure` and `materialize`, and `Live::clone_bytes` reports what `Ensured::bytes_transferred` measured.

`RepoCache` (a depth-1 bare mirror per repository, delta fetches, a 100 MB LRU cap from
`edge_cache.max_mb`) and `prune_finished_workdirs` are built and tested against real local git
remotes, but nothing in the live session path calls them yet. Today `Live::clone_repo` still goes
through `github_clone`, which keeps its own on-disk copy and reports `cached: true` on a repeat, so
a repeat run is already cheap, but that copy is not capped by `edge_cache.max_mb`.

`Live::clone_bytes` approximates `bytes_transferred` for a fresh download by the unpacked size of
the checkout (an upper bound: the archive travels compressed). The cache measures real growth.

A resumed session that lost its checkout folder is rebuilt by cloning again and replaying the saved
patches (`snapshot.rs`); with the cache wired in that clone would be a delta.
