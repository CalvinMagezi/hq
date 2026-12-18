# The HQ home screen ships a hand-written baseline profile, not a generated one

**Reason skipped:** the generator launches the home activity and needs the home role, which has to be granted on the device after install and before the test runs, and a Gradle connected run cannot sequence that. It failed with "Home page did not open" on the A32.
**Date:** 2026-12-19
**Where:** `apps/android/baselineprofile/`, `apps/android/home/src/main/baseline-prof.txt`
**Remove when:** the generator sets the role itself (or runs against a phone where the home app is already the default) and its output replaces the starter file.

`./gradlew :baselineprofile:assemble` runs the connected generator on any attached phone, so do not use it as a compile check. Use `:baselineprofile:compileNonMinifiedReleaseKotlin`. No startup time or memory figure was measured on the A32 yet.
