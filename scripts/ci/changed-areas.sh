#!/usr/bin/env bash
# Decides which CI jobs a pull request can affect, from the files it changes.
#
# Input (environment): BASE and HEAD (commit ids), EVENT_NAME (defaults to GITHUB_EVENT_NAME).
# Output: one `area=true|false` line each for rust, web_app, android, site, installer, workflows and
# macos, appended to $GITHUB_OUTPUT (stdout when that is unset, for local runs).
#
# `macos` is narrower than the rest: it decides only the job that waits for a real Mac runner, which
# GitHub often cannot supply. Every Rust change still compile-checks the macOS build on Linux
# (scripts/ci/macos-cross-check.sh), so a Mac runner adds linking and running the binary. It is true
# for what can change those: dependencies, build scripts, vendored code and Mac code.
#
# The rule is: when in doubt, run everything. Every flag is true when this is not a pull request
# (pushes to main refresh the caches and run the whole suite), when BASE or HEAD is missing, when
# git fails, when the diff is empty, and when any changed path is not listed below. A skipped job
# never hides a failure; a wrongly skipped one would, so the list is short and every entry says why.
#
# Run: BASE=<sha> HEAD=<sha> EVENT_NAME=pull_request bash scripts/ci/changed-areas.sh
set -uo pipefail

rust=false web_app=false android=false site=false installer=false workflows=false macos=false

all_true() { rust=true web_app=true android=true site=true installer=true workflows=true macos=true; }

emit() {
    local out=${GITHUB_OUTPUT:-/dev/stdout}
    {
        echo "rust=$rust"
        echo "web_app=$web_app"
        echo "android=$android"
        echo "site=$site"
        echo "installer=$installer"
        echo "workflows=$workflows"
        echo "macos=$macos"
    } >> "$out"
}

fail_open() {
    echo "changed-areas: $1; running everything" >&2
    all_true
    emit
    exit 0
}

event=${EVENT_NAME:-${GITHUB_EVENT_NAME:-}}
base=${BASE:-}
head=${HEAD:-}

[ "$event" = pull_request ] || fail_open "event is '${event:-unset}', not a pull request"
[ -n "$base" ] && [ -n "$head" ] || fail_open "BASE or HEAD is not set"
case "$base" in *[!0]*) ;; *) fail_open "BASE is the null commit" ;; esac

files=$(git diff --name-only --no-renames -z "$base...$head" | tr '\0' '\n') \
    || fail_open "git diff failed"
[ -n "$files" ] || fail_open "the diff is empty"
merge_base=$(git merge-base "$base" "$head") || fail_open "git merge-base failed"

# Source that only a Mac builds or that names a symbol the linker has to find.
mac_code='target_os *= *"macos"|target_vendor *= *"apple"|not\((any\()?target_os *= *"linux"|extern +"(C|system)"|#\[link'

# True when the file held Mac code before the change or holds it after, or git cannot tell.
mentions_mac_code() {
    local rev rc
    for rev in "$merge_base" "$head"; do
        git cat-file -e "$rev:$1" 2> /dev/null || continue # added or deleted by this change
        rc=0
        git grep -q -E -e "$mac_code" "$rev" -- ":(literal)$1" || rc=$?
        [ "$rc" -eq 1 ] || return 0
    done
    return 1
}

needs_a_mac() {
    case "$1" in
        Cargo.toml | Cargo.lock | .cargo/* | crates/*/Cargo.toml | crates/*/build.rs | third_party/*) return 0 ;;
        scripts/ci/macos-* | scripts/ci/ziglang-* | scripts/ci/install-rust.sh) return 0 ;;
        crates/*macos* | crates/*darwin* | crates/*launchd* | crates/*seatbelt*) return 0 ;;
        crates/*.rs) mentions_mac_code "$1" ;;
        *) return 1 ;;
    esac
}

unknown=
while IFS= read -r f; do
    if [ "$macos" = false ] && needs_a_mac "$f"; then macos=true; fi
    case "$f" in
        # A change to this file can change every job in it.
        .github/workflows/ci.yml) all_true ;;
        .github/workflows/* | .github/actionlint.yaml | .github/zizmor.yml) workflows=true ;;
        # CODEOWNERS, issue and PR templates: no job reads them.
        .github/*) ;;

        # Test data the web and phone tests read too.
        crates/hq-web/tests/fixtures/*) rust=true web_app=true android=true ;;
        # The Rust workspace and everything that feeds a Rust build or test.
        crates/* | third_party/* | Cargo.toml | Cargo.lock) rust=true android=true ;;
        .cargo/* | deny.toml | .config/*) rust=true ;;
        # Shared samples, replayed by a step in the clippy job.
        fixtures/*) rust=true ;;
        # Key shapes generated from hq-core; a Rust test catches a hand edit.
        apps/android/*/SecretShapes.gen.kt) rust=true android=true ;;
        # hq-web embeds the built app; hq-desktop tests read apps/desktop.
        apps/hq-web/*) rust=true web_app=true ;;
        apps/strings/*) rust=true web_app=true android=true ;;
        # Colour tokens, written into the web, Mac and phone sources.
        apps/tokens/*) web_app=true android=true rust=true ;;
        apps/desktop/*) rust=true ;;
        # Chat frames generated from hq-core; a Rust test catches a hand edit.
        apps/android/*/ServerFrame.gen.kt) rust=true android=true ;;
        apps/android/*) android=true ;;
        apps/site/* | apps/deploy/*) site=true ;;
        packages/*) installer=true ;;
        # The Windows installer scripts are tested by the PowerShell job and checked by the site.
        scripts/windows/*) rust=true site=true installer=true ;;
        scripts/check-site-install-scripts.sh) rust=true site=true ;;
        scripts/check-android-alignment.sh) rust=true android=true ;;
        # The policy check reads the workflow files, and runs in the job that lints them.
        scripts/ci/workflow-policy*) rust=true workflows=true ;;
        scripts/*) rust=true ;;

        # Two Rust tests read these files (hq-core config tests, hq-desktop shell_config).
        README.md) rust=true ;;
        # The site renders docs/*.md and serves docs/media, and one Rust test reads DESKTOP.md.
        docs/media/*) site=true ;;
        docs/DESKTOP.md) rust=true site=true ;;
        # Prose nobody builds: nested docs (plans, security), and Markdown or licence files at the root.
        docs/*/*) ;;
        docs/*.md) site=true ;;
        docs/*) ;;
        changelog.d/*) ;;
        */*) unknown=$f ;;
        *.md | LICENSE | NOTICE) ;;
        *) unknown=$f ;;
    esac
    [ -z "$unknown" ] || fail_open "unlisted path '$unknown'"
done <<< "$files"

emit
