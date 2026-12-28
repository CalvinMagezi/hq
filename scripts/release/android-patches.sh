#!/usr/bin/env bash
# Small phone updates: patches that rebuild a release's APKs from the ones a phone already has.
#
#   android-patches.sh make  --repo OWNER/REPO --manifest FILE --tags FILE --out DIR --tool hq-apkpatch [--count N]
#     MANIFEST is the release's android-channel.json and TAGS its earlier releases, newest first, one a
#     line. For the app and for the engine, writes a patch from each of the N newest earlier versions.
#
#   android-patches.sh merge --current FILE --manifest FILE --repo OWNER/REPO --tag TAG --dir DIR --seq N --out FILE
#     CURRENT is the manifest phones read now (signature already checked), MANIFEST the one the patches
#     were made for. Adds what is in DIR to CURRENT. Exits 3 when CURRENT offers other APKs by now.
#
# A phone keeps a rebuilt APK only when its size and SHA-256 match the signed manifest, and downloads the
# whole APK otherwise, so a release without patches costs data and nothing else.
set -euo pipefail

# A patch bigger than this share of the APK is not worth a second way to fail.
MAX_PERCENT=60
# Which earlier versions get a patch, counted back from this one. Releases come many times a day, so a
# phone is often more than a few behind: dense near the newest, sparse further back.
PICK=" 1 2 3 4 6 8 12 16 24 32 "
PACKAGES=(app engine)

die() { echo "android-patches.sh: $*" >&2; exit "${2:-1}"; }

mode=${1:-}
[ "$mode" = make ] || [ "$mode" = merge ] || die "usage: android-patches.sh make|merge ..." 2
shift
repo="" manifest="" tags="" out="" tool="" count=8 current="" tag="" dir="" seq=""
while [ $# -gt 0 ]; do
    [ $# -ge 2 ] || die "missing value for $1" 2
    case "$1" in
        --repo) repo=$2 ;;
        --manifest) manifest=$2 ;;
        --tags) tags=$2 ;;
        --out) out=$2 ;;
        --tool) tool=$2 ;;
        --count) count=$2 ;;
        --current) current=$2 ;;
        --tag) tag=$2 ;;
        --dir) dir=$2 ;;
        --seq) seq=$2 ;;
        *) die "unknown argument $1" 2 ;;
    esac
    shift 2
done
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || die "bad repo" 2
[ -f "$manifest" ] || die "no manifest" 2
base=${RELEASE_BASE_URL:-https://github.com}

sum_of() {
    local sum
    if command -v sha256sum >/dev/null; then sum=$(sha256sum "$1"); else sum=$(shasum -a 256 "$1"); fi
    echo "${sum%% *}"
}

asset_of() { case "$1" in app) echo agent-hq-android ;; *) echo "agent-hq-$1-android" ;; esac; }

# The entry for a package in a manifest as {versionCode,url,sha256}, or nothing.
entry_of() {
    case "$2" in
        app) jq -c 'select(.url) | {versionCode, url, sha256}' "$1" ;;
        *) jq -c --arg p "$2" '.[$p] // empty | {versionCode, url, sha256}' "$1" ;;
    esac
}

# Fetches the APK an entry names into $2; false when the link is not ours or the bytes are not its hash.
fetch() {
    local url sha
    url=$(jq -r .url <<< "$1")
    sha=$(jq -r .sha256 <<< "$1")
    case "$url" in
        *..*) return 1 ;;
        "$base/$repo/releases/download/"v*.apk) ;;
        *) return 1 ;;
    esac
    curl -fsSL --retry 3 -o "$2" "$url" && [ "$(sum_of "$2")" = "$sha" ]
}

make_patches() {
    [ -f "$tags" ] && [ -n "$out" ] && [ -x "$tool" ] && [[ "$count" =~ ^[0-9]+$ ]] ||
        die "make needs --tags, --out, --tool and a --count" 2
    mkdir -p "$out"
    local work package target code older entry from seen made size whole
    work=$(mktemp -d)
    # shellcheck disable=SC2064
    trap "rm -rf '${work:?}'" EXIT

    # The earlier releases' manifests, fetched once for both packages.
    local n=0
    while read -r older; do
        [[ "$older" =~ ^v[0-9A-Za-z._-]+$ ]] || continue
        n=$((n + 1))
        curl -fsSL --retry 3 -o "$work/$(printf '%04d' "$n").json" \
            "$base/$repo/releases/download/$older/android-channel.json" || rm -f "$work/$(printf '%04d' "$n").json"
    done < "$tags"

    for package in "${PACKAGES[@]}"; do
        target=$(entry_of "$manifest" "$package")
        [ -n "$target" ] || continue
        code=$(jq -r .versionCode <<< "$target")
        fetch "$target" "$work/new.apk" || die "could not fetch this release's $package APK"
        whole=$(wc -c < "$work/new.apk" | tr -d ' ')
        seen=" $code " made=0 back=0
        for older in "$work"/[0-9]*.json; do
            [ -f "$older" ] && [ "$made" -lt "$count" ] || continue
            entry=$(entry_of "$older" "$package") || continue
            [ -n "$entry" ] || continue
            from=$(jq -r .versionCode <<< "$entry")
            [[ "$from" =~ ^[0-9]+$ ]] && [ "$from" -lt "$code" ] && [[ "$seen" != *" $from "* ]] || continue
            seen="$seen$from "
            back=$((back + 1))
            [[ "$PICK" == *" $back "* ]] || continue
            fetch "$entry" "$work/old.apk" || continue
            made=$((made + 1))
            local patch="$out/$(asset_of "$package").from-$from.patch"
            if ! "$tool" diff "$work/old.apk" "$work/new.apk" "$patch"; then
                echo "android-patches.sh: no $package patch from $from" >&2
                rm -f "$patch"
                continue
            fi
            size=$(wc -c < "$patch" | tr -d ' ')
            if [ $((size * 100)) -gt $((whole * MAX_PERCENT)) ]; then
                rm -f "$patch"
            else
                echo "$package from $from: $size of $whole bytes"
            fi
        done
    done
}

merge_manifest() {
    [ -f "$current" ] && [ -d "$dir" ] && [ -n "$out" ] && [[ "$seq" =~ ^[0-9]+$ ]] &&
        [[ "$tag" =~ ^v[0-9A-Za-z._-]+$ ]] || die "merge needs --current, --tag, --dir, --seq and --out" 2
    local package now next file name from list
    for package in "${PACKAGES[@]}"; do
        now=$(entry_of "$current" "$package")
        next=$(entry_of "$manifest" "$package")
        [ "$now" = "$next" ] || die "phones are offered another $package APK by now; no patches added" 3
    done
    cp "$current" "$out"
    for package in "${PACKAGES[@]}"; do
        [ -n "$(entry_of "$manifest" "$package")" ] || continue
        list='[]'
        for file in "$dir/$(asset_of "$package")".from-*.patch; do
            [ -f "$file" ] || continue
            name=${file##*/}
            from=${name#"$(asset_of "$package")".from-}
            from=${from%.patch}
            [[ "$from" =~ ^[0-9]+$ ]] || die "a patch with an odd name: $name"
            list=$(jq -c --argjson from "$from" --arg url "$base/$repo/releases/download/$tag/$name" \
                --argjson size "$(wc -c < "$file" | tr -d ' ')" --arg sha "$(sum_of "$file")" \
                '. + [{from:$from, url:$url, size:$size, sha256:$sha}]' <<< "$list")
        done
        if [ "$package" = app ]; then
            jq --argjson list "$list" '.patches = $list' "$out" > "$out.tmp"
        else
            jq --arg p "$package" --argjson list "$list" '.[$p].patches = $list' "$out" > "$out.tmp"
        fi
        mv "$out.tmp" "$out"
    done
    jq --argjson seq "$seq" '.seq = $seq' "$out" > "$out.tmp"
    mv "$out.tmp" "$out"
}

if [ "$mode" = make ]; then make_patches; else merge_manifest; fi
