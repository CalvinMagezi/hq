#!/usr/bin/env bash
# Puts the previous release's APK back in place of a freshly built one when nothing it is built from
# changed, so phones are offered an update only for what is really new.
#   android-reuse.sh --dir DIR --repo OWNER/REPO --code N --plan FILE [--previous MANIFEST] [--engine on|off] [--rev REV]
#
# DIR holds the freshly built APKs under their release names and N is their version code. MANIFEST is the
# previous release's android-channel.json, with its signature already checked by the caller. A reused APK
# keeps its version code (Android then sees nothing new) and is attached to the new release like any other.
# FILE gets what android-channel.sh needs to describe the result.
#
# Anything that goes wrong with a reuse keeps the fresh build: that is one needless update, never a wrong one.
# --engine off is the switch back to how releases worked before the engine: the app is always fresh and no
# engine is offered.
set -euo pipefail

dir="" repo="" code="" plan="" previous="" engine=on rev=HEAD
while [ $# -gt 0 ]; do
    [ $# -ge 2 ] || { echo "android-reuse.sh: missing value for $1" >&2; exit 2; }
    case "$1" in
        --dir) dir=$2 ;;
        --repo) repo=$2 ;;
        --code) code=$2 ;;
        --plan) plan=$2 ;;
        --previous) previous=$2 ;;
        --engine) engine=$2 ;;
        --rev) rev=$2 ;;
        *) echo "android-reuse.sh: unknown argument $1" >&2; exit 2 ;;
    esac
    shift 2
done
[ -d "$dir" ] && [ -n "$repo" ] && [ -n "$plan" ] && [[ "$code" =~ ^[0-9]+$ ]] ||
    { echo "usage: android-reuse.sh --dir DIR --repo OWNER/REPO --code N --plan FILE [--previous MANIFEST] [--engine on|off] [--rev REV]" >&2; exit 2; }
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || { echo "android-reuse.sh: bad repo" >&2; exit 2; }
# Only the exact word turns the engine on, so a mistyped switch falls back to the old behaviour.
[ "$engine" = on ] || engine=off

here=$(cd "$(dirname "$0")" && pwd)
base=${RELEASE_BASE_URL:-https://github.com}

asset_of() {
    case "$1" in
        app) echo agent-hq-android.apk ;;
        *) echo "agent-hq-$1-android.apk" ;;
    esac
}

sum_of() {
    local sum
    if command -v sha256sum >/dev/null; then sum=$(sha256sum "$1"); else sum=$(shasum -a 256 "$1"); fi
    echo "${sum%% *}"
}

# The previous entry for a package as JSON, or "null".
entry_of() {
    [ -n "$previous" ] && [ -f "$previous" ] || { echo null; return; }
    case "$1" in
        app) jq -c '{versionCode, url, sha256, inputs, version}' "$previous" ;;
        *) jq -c --arg p "$1" '.[$p] // null' "$previous" ;;
    esac
}

# True when the previous APK of this package is now in DIR.
reuse() {
    local package=$1 fingerprint=$2 entry url sha asset fetched
    entry=$(entry_of "$package")
    [ "$(jq -r '.inputs // empty' <<< "$entry")" = "$fingerprint" ] || return 1
    url=$(jq -r '.url // empty' <<< "$entry")
    sha=$(jq -r '.sha256 // empty' <<< "$entry")
    asset=$(asset_of "$package")
    case "$url" in
        *..*) return 1 ;;
        "$base/$repo/releases/download/"v*"/$asset") ;;
        *) echo "android-reuse.sh: the previous $package link is not one of ours; keeping the new build" >&2; return 1 ;;
    esac
    fetched="$work/$asset"
    if ! curl -fsSL --retry 3 -o "$fetched" "$url"; then
        echo "android-reuse.sh: could not fetch the previous $package; keeping the new build" >&2
        return 1
    fi
    if [ "$(sum_of "$fetched")" != "$sha" ]; then
        echo "android-reuse.sh: the previous $package does not match its signed hash; keeping the new build" >&2
        return 1
    fi
    mv "$fetched" "$dir/$asset"
    echo "android-reuse.sh: $package did not change" >&2
}

work=$(mktemp -d)
trap 'rm -rf "${work:?}"' EXIT

packages=(app home keys)
[ "$engine" = off ] || packages+=(engine)

result='{}'
app_code=$code
for package in "${packages[@]}"; do
    fingerprint=$(bash "$here/android-inputs.sh" "$package" "$rev")
    reused=false
    # Without an engine the app is the only way hq reaches the phone, so it is always the new build.
    if ! { [ "$package" = app ] && [ "$engine" = off ]; } && reuse "$package" "$fingerprint"; then
        reused=true
    fi
    item=$(jq -cn --arg inputs "$fingerprint" --argjson reused "$reused" '{inputs:$inputs, reused:$reused}')
    if [ "$package" = app ] && [ "$reused" = true ]; then
        app_code=$(entry_of app | jq -r .versionCode)
        item=$(jq -c --arg version "$(entry_of app | jq -r '.version // empty')" \
            'if $version == "" then . else .version = $version end' <<< "$item")
    fi
    if [ "$package" = engine ]; then
        # The oldest app a build runs with belongs to the build: a reused one keeps what it was published with.
        min=""
        [ "$reused" = false ] || min=$(entry_of engine | jq -r '.minApp // empty')
        item=$(jq -c --argjson min "${min:-$app_code}" '.minApp = $min' <<< "$item")
    fi
    result=$(jq -c --arg p "$package" --argjson item "$item" '.[$p] = $item' <<< "$result")
done
echo "$result" > "$plan"
