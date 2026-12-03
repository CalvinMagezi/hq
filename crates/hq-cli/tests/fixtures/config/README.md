# Config fixtures

Each file here is exactly what one of the phone app's config writers produces. The Rust test
`startup_after_config_writers.rs` starts the real `hq` against every one of them, so a writer
that makes `hq` exit on start fails CI.

The `phone-first-run-*` files are the Kotlin `ConfigYaml.withBackend` output for the inputs named
in `ConfigYamlFixturesTest` (`apps/android`). That test fails when the Kotlin writer changes,
and the fix is to regenerate the file here from its output, so the Rust side always tests what
the phone really writes.

The other two writers (web setup, model picker) are Rust: the test calls them directly rather
than keeping copies.

`scripts/ci/startup-smoke.sh` runs the release binary on every `*.yaml` here as well, so a new
fixture is picked up by both checks.
