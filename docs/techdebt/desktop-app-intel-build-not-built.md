# The Mac desktop app is built for Apple Silicon only

**Reason skipped:** the signed desktop channel (`desktop-channel.json`, schema 1) names one app tarball and one `hq` tarball, both `darwin-aarch64`, and the app's updater (`crates/hq-desktop/src/update/`) reads exactly that. An Intel build needs a schema 2 (an entry per architecture), the updater choosing by architecture, and a release leg that cannot be tried without a release run, so it was not done blind while adding the Intel MacBook Air (2026-12-20).
**Date:** 2026-12-20
**Where:** `.github/workflows/release.yml` (job `desktop-app`, `desktop-publish`), `scripts/release/desktop-channel.sh`, `crates/hq-desktop/src/update/channel.rs`, `docs/DESKTOP.md` ("Updates")
**Remove when:** a release carries `hq-desktop-<version>-darwin-x86_64.tar.gz` and an Intel Mac's app updates itself from it.

What an Intel Mac can do today: the `hq` CLI (`hq-<version>-darwin-x86_64.tar.gz`, from `install.sh --pair`), which is everything a helper host needs. Only the window is missing.

The slice that closes it, in order:

1. `desktop-app-intel` job in `release.yml`: the same steps as `desktop-app` with
   `rustup target add x86_64-apple-darwin` and `bun run tauri build --bundles app --target x86_64-apple-darwin`; the bundle is then under `src-tauri/target/x86_64-apple-darwin/release/bundle/macos/`. It runs on the arm runner (cross build), has no secrets, and nothing but the publish job waits on it.
2. `desktop-channel.sh` writes `schema: 2` with `apps: { "darwin-aarch64": {...}, "darwin-x86_64": {...} }` and keeps the schema 1 `app`/`hq` fields for the arm entry, so an app that predates the change still updates.
3. The updater picks its entry with `std::env::consts::ARCH` (and `sysctl.proc_translated`, as `install.sh` does for Rosetta) and refuses a description with no entry for it.
4. `docs/DESKTOP.md` and `docs/UPDATE_SYSTEM.md` name the second tarball.

An Intel machine that only hosts helpers does not need any of this; do it when an Intel Mac is to be used as a front office.
