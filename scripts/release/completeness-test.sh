#!/usr/bin/env bash
# Tests completeness.sh. Run: bash scripts/release/completeness-test.sh
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
v=1.2.3-main.4

full="hq-desktop-$v-darwin-aarch64.tar.gz
desktop-channel.json
desktop-channel.json.minisig
hq-desktop-$v-darwin-x86_64.tar.gz
desktop-channel-x86_64.json
desktop-channel-x86_64.json.minisig
hq-$v-darwin-aarch64.tar.gz
hq-$v-darwin-x86_64.tar.gz
manifest-darwin-aarch64.json
manifest-darwin-aarch64.json.minisig
manifest-darwin-x86_64.json
manifest-darwin-x86_64.json.minisig
agent-hq-android.apk
agent-hq-home-android.apk
agent-hq-keys-android.apk
agent-hq-engine-android.apk
android-channel.json
android-channel.json.minisig"

check() { # name, assets, expected output
    local got
    got=$(printf '%s\n' "$2" | bash "$here/completeness.sh" --version "$v")
    [ "$got" = "$3" ] || { printf 'completeness-test: %s\nwanted:\n%s\ngot:\n%s\n' "$1" "$3" "$got" >&2; exit 1; }
}
without() { grep -Fxv -- "$1" <<< "$full"; }

check "a complete release says nothing" "$full" ""
check "an app with no description is missing" "$(without desktop-channel.json)" "Mac app for Apple Silicon"
check "one architecture is named alone" "$(without "hq-desktop-$v-darwin-x86_64.tar.gz")" "Mac app for Intel"
check "the Mac hq is its own piece" "$(without "hq-$v-darwin-aarch64.tar.gz")" "hq for Apple Silicon Macs"
check "a missing APK" "$(without agent-hq-keys-android.apk)" "Android apps"
check "a Mac hq no updater can find is missing" "$(without manifest-darwin-x86_64.json)" "hq for Intel Macs"
got=$(printf 'agent-hq-android.apk\n' | bash "$here/completeness.sh" --version "$v" --without-mac)
[ "$got" = "Android apps" ] || { echo "completeness-test: --without-mac named a Mac piece: $got" >&2; exit 1; }
check "nothing attached" "" "Mac app for Apple Silicon
Mac app for Intel
hq for Apple Silicon Macs
hq for Intel Macs
Android apps"

# A GitHub that cannot save the notes must not fail the step: the Mac builds start after it.
fake=$(mktemp -d)
trap 'rm -rf "${fake:?}"' EXIT
printf '#!/bin/sh\n[ "$2" = view ] && { echo agent-hq-android.apk; exit 0; }\necho "HTTP 500" >&2\nexit 1\n' > "$fake/gh"
chmod +x "$fake/gh"
got=$(PATH="$fake:$PATH" RETRY_SECS=0 GITHUB_OUTPUT="$fake/out" bash "$here/release-notes.sh" \
    --tag "v$v" --sha abc --run-url https://example.com --without-mac 2>/dev/null) ||
    { echo "completeness-test: notes that cannot be saved failed the step" >&2; exit 1; }
grep -q "could not write the notes" <<< "$got" && grep -qx complete=false "$fake/out" ||
    { printf 'completeness-test: a failed save was not reported:\n%s\n' "$got" >&2; exit 1; }
echo "completeness: all cases passed"
