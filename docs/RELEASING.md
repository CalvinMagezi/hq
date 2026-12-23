---
audience: owner
order: 25
summary: "How to run a Release by hand, what to check when a merge to main builds nothing, and which changes wait for the owner to install them."
updated: 2026-12-23
---

# Running and unsticking a Release

Every push to `main` runs the **Release** workflow: test, build Linux and web, sign, publish, then the
Android APK. When that is out it starts **Release (Mac)**, which adds the Mac `hq` and app to the same
release (`docs/UPDATE_SYSTEM.md`, "Mac builds"). Servers and the phone never wait for a Mac.
Release is serialized (one at a time, a newer waiting run replaces an older waiting one) and takes about
40 to 60 minutes. Start here when a merge has not produced a build.

## Run a Release by hand

Any of these starts the same run on `main`:

- **Phone or browser:** GitHub, the repository, Actions, Release, Run workflow, branch `main`, Run.
  Leave both inputs alone (`requires_db_snapshot` is for a schema change that needs the database
  restored on rollback, and `min_updater_version` strands older updaters if raised).
- **Laptop:** `gh workflow run release.yml --ref main`
- **Laptop, only if it is missing:** `scripts/release/status.sh --run` (prints main's head, the newest
  release and the last Release runs first, and starts one only when main's head has none).

A cloud session cannot do this: its token gets a 403 on workflow dispatch. Use one of the above.

## It did not start after a merge

Check, in this order:

1. `scripts/release/status.sh`. If main's head has a Release run, it is not missing: look at its jobs.
   Release waits for the one before it, so a run that says "queued" with another Release running is
   normal.
2. If it says no run, look at the Actions page for **any** workflow starting on that push (CI,
   Android). If none started either, GitHub dropped the push event. That happened on 2026-12-02: four
   merges in a row started nothing while pull request events kept working, and GitHub does not
   replay a dropped push. Run Release by hand (above).
3. If nothing starts even by hand, check github.com/githubstatus and the repository's Actions
   settings and billing page (hosted minutes used up, Actions disabled).

**Release watchdog** (`release-watchdog.yml`) does step 2 for you: every 20 minutes it looks at
main's head and, if it has no Release run after 15 minutes, starts one. It never starts a second run
for a commit that already has one, so a red Release is not retried in a loop. It cannot help if
Actions itself is down.

**One retry for a missing runner.** GitHub sometimes cannot give a build job a runner ("The job
was not acquired by Runner of type hosted even after multiple attempts"; a capacity notice sits next
to it). The watchdog re-runs the failed jobs of the newest Release, and of the newest Release (Mac),
once, first attempt only, when a failed or cancelled job carries that message, or its log shows a
package download refused with 429 or a 5xx (Maven Central did that to the Android APK build). A
Release that already published something is left alone. Every other red run waits for a person.

**An incomplete release says so.** The last job of Release, "Say what the release lacks, start the
Mac builds", compares the release's files with `scripts/release/completeness.sh` (Mac files are not
counted there) and writes anything missing into the release notes. If the commit is still main's head
and no other Release run is waiting, it starts one. A commit gets at most three runs. Release (Mac)
rewrites the notes again when it finishes, this time counting the Mac files. A published release is
never edited apart from its notes and the Mac files added to it.

**Mac builds run on their own.** Each processor has its own build and publish job, so a shortage of
one kind of runner does not stop the other. A newer waiting build replaces an older waiting one, so
some releases get no Mac files and Macs move to the next one that has them. A failed Mac `hq` build
leaves that processor's Mac pointer where it was. A Mac app that fails to build still publishes `hq`
and turns the publish job red; the error is in the app steps of the build job.

## A Release went red

Read the failing job before re-running. The flaky ones:

- **Maven (Android APK, app CI):** a dropped Maven Central or Google download. The Gradle build now
  retries each download (`apps/android/gradle.properties`) and the Gradle steps retry as a whole
  (`scripts/ci/retry.sh`). If it still fails, re-run the failed jobs.
- **`bun install` integrity check failed for tarball:** the npm registry served a bad file. The
  install steps retry; re-run if it persists.
- **A yanked crate (cargo-deny, cargo audit):** a real signal, not a flake. Run `cargo update -p <crate>`
  and merge the lockfile change; the check goes green on the next push.

Re-run only the failed jobs from the run page ("Re-run failed jobs"). A completed Release run number
is immutable: a re-run of the same run number that already published fails clearly, so start a new
run instead (`deploy/runner/RUNBOOK.md`, "Release model").

## Long waits are not stalls

A run that has been queued for under an hour behind another Release is waiting its turn. Only
worry when nothing at all is running and main's head has no run.

## Changes that reach the phone wait for you

A phone cannot repair itself: if the app's `hq` exits on start, there is no terminal to fix the
config with, and the app can only be reinstalled. So a change that can affect what the Android app
runs is **not merged overnight, and not merged while you are away, until you have installed the
build on your phone and seen it start.** Tests and CI do not replace that, because CI never runs
the Android binary (see "What CI checks on startup" below).

That covers anything under `apps/android/`, `crates/hq-cli/src/android_runtime.rs`, the code that
writes or reads `config.yaml` (`crates/hq-core/src/config/`, the model picker, web setup, the
first-run flow), the bridge, and dependency or feature changes that alter the phone binary. When
an unattended thread has one of these ready and green, it leaves the pull request open and says so,
and does not turn on auto-merge. Everything else keeps merging on green.

## What CI checks on startup

`hq --version` does not read the config, and once passed every check while a bad `config.yaml`
made `hq` exit 1. Two checks now start the real binary on what HQ's own writers produce:

- `crates/hq-cli/tests/startup_after_config_writers.rs` runs in the normal test job. It writes
  configs with the web setup and the model picker (the real functions) and loads the phone's
  first-run output from `crates/hq-cli/tests/fixtures/config/`, then runs `hq` with the phone's
  environment and requires it to start and leave the file unchanged. A Kotlin test
  (`ConfigYamlFixturesTest`) keeps those fixtures equal to what the phone writer really writes.
- `scripts/ci/startup-smoke.sh` runs the **release** binary on the same fixtures, in the Release
  workflow right after `--version`.

Neither runs on Android itself: the Linux runner cannot run the cross-built bionic binary, and
there is no emulator job. They cover the config and startup code, which is where a phone cannot
recover. They do not cover the Android C library, the app's own process handling or the keystore,
so the install-and-see-it-start step above stays.
