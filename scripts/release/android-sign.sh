#!/usr/bin/env bash
# Signs unsigned release APKs with the app signing key and nothing else.
#   android-sign.sh --out DIR APK...
# Each APK is written to DIR under its own name, with "-unsigned" taken off. The key comes from
# $ANDROID_KEYSTORE_B64 (the keystore, base64), $ANDROID_KEYSTORE_PASSWORD (one password for the store
# and the key) and $ANDROID_KEY_ALIAS. The keystore lives only in a tmpfs file with mode 600 and is
# shredded on exit.
#
# Gradle never sees the key: it runs plugins and libraries from the internet, and this key cannot be
# replaced (a phone only accepts an update signed by the key it already knows). So the build makes
# unsigned APKs, and this runs in a job of its own that builds nothing (release.yml, "Sign Android APK").
# Needs apksigner from the Android SDK build-tools, as android-check.sh does.
set -euo pipefail

[ $# -ge 3 ] && [ "$1" = --out ] || { echo "usage: android-sign.sh --out DIR APK..." >&2; exit 2; }
out=$2
shift 2
for name in ANDROID_KEYSTORE_B64 ANDROID_KEYSTORE_PASSWORD ANDROID_KEY_ALIAS; do
    [ -n "${!name:-}" ] || { echo "android-sign.sh: $name is not set" >&2; exit 1; }
done

sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
if [ -n "$sdk" ]; then
    tools=$(find "$sdk/build-tools" -mindepth 1 -maxdepth 1 -type d 2>/dev/null | sort -V | tail -n 1 || true)
    [ -z "$tools" ] || PATH="$tools:$PATH"
fi
command -v apksigner >/dev/null || { echo "android-sign.sh: apksigner not found" >&2; exit 1; }

umask 077
base=${SIGN_TMPFS:-/dev/shm}
[ -d "$base" ] && [ -w "$base" ] || base=${TMPDIR:-/tmp}
dir=$(mktemp -d "$base/apksign.XXXXXX")
cleanup() {
    if command -v shred >/dev/null; then shred -u "$dir/release.jks" 2>/dev/null || true; fi
    rm -rf "${dir:?}"
}
trap cleanup EXIT
printf '%s' "$ANDROID_KEYSTORE_B64" | base64 -d > "$dir/release.jks"

mkdir -p "$out"
for apk in "$@"; do
    [ -f "$apk" ] || { echo "android-sign.sh: no such file $apk" >&2; exit 1; }
    name=$(basename "$apk")
    # The same schemes every release has used. v4 would only add a side file nothing reads.
    apksigner sign --ks "$dir/release.jks" --ks-key-alias "$ANDROID_KEY_ALIAS" \
        --ks-pass env:ANDROID_KEYSTORE_PASSWORD --key-pass env:ANDROID_KEYSTORE_PASSWORD \
        --v1-signing-enabled true --v2-signing-enabled true --v3-signing-enabled true --v4-signing-enabled false \
        --in "$apk" --out "$out/${name/-unsigned/}"
done
