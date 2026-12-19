# The home baseline profile keeps one wildcard for our own package

**Reason skipped:** the device-generated profile lists our classes as `online/agenthq/home/...`, which the personal-data scan reads as `/home/<letter>` and rejects, and a pull request cannot widen the scan's allow list. So the profile file holds the generated library and framework rules plus one wildcard for our package.
**Date:** 2026-12-19
**Where:** the home module's `src/main/baseline-prof.txt`
**Remove when:** the scan's allow list (on `main`) skips this file, so the full generated profile can be committed as is.

Regenerate on a phone with `./gradlew :home:generateBaselineProfile` (it needs the release signing env vars so the benchmark build matches the installed signature; the run uninstalls the home package, so reinstall the release build and set the home role afterwards). Then drop the lines containing our package. `copyReleaseBaselineProfileIntoSrc` writes `src/release/generated` in the home module, which must not be committed.
