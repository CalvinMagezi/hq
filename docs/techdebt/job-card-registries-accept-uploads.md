# A job's helper can upload to the package registries it may download from

**Reason skipped:** the egress proxy allows a host and port, not a request method or a path, so it cannot tell `npm install` from `npm publish`, or `cargo build` from `cargo publish`. Narrowing it needs a proxy that reads methods, or a registry mirror the owner runs.
**Date:** 2026-12-12
**Where:** `crates/hq-core/src/job_card.rs` (`PACKAGE_REGISTRIES`, `REGISTRY_WARNING`), `crates/hq-tools/src/harness_session/job_card.rs` (`registries`)
**Remove when:** the egress proxy can allow downloads only (GET and HEAD) for the registries, or the job's helper installs from a read-only mirror.

What stops the damage today: the helper has no registry credentials (the strict sandbox hides every login, and no `.env` is copied into its worktree), so a publish would fail for lack of a token; what it could still do is send data in a request body to a registry host. The job card says so in plain words on the card itself.
