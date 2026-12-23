#!/usr/bin/env bash
# Points the Mac pointers of channel-stable at the newest release, no newer than the one being
# promoted, that has a build for that architecture. Mac builds are published after the release and
# a newer one can overtake them, so the promoted release itself may have none.
#   promote-mac.sh --tag TAG --seq N --work DIR
# Run from the repository root with GH_REPO, a `gh` that can write releases, and sign.sh's
# signing variables. An architecture with no build anywhere near keeps its pointer.
set -euo pipefail

tag="" seq="" work=""
die() { echo "promote-mac.sh: $*" >&2; exit 1; }
while [ $# -gt 0 ]; do
    [ $# -ge 2 ] || die "missing value for $1"
    case "$1" in
        --tag) tag=$2 ;;
        --seq) seq=$2 ;;
        --work) work=$2 ;;
        *) die "unknown argument $1" ;;
    esac
    shift 2
done
[ -n "$tag" ] && [[ "$seq" =~ ^[0-9]+$ ]] && [ -n "$work" ] && [ -n "${GH_REPO:-}" ] ||
    die "usage: GH_REPO=... promote-mac.sh --tag TAG --seq N --work DIR"
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-main\.[0-9]+)?$ ]] || die "bad tag '$tag'"
here=$(cd "$(dirname "$0")" && pwd)
pubkey=release/minisign.pub
MAX_LOOKS=30

rm -rf "$work"
mkdir -p "$work"
# The promoted tag, then older main releases of its line, newest first.
candidates=$( {
    echo "$tag"
    gh release list --limit 100 --json tagName --jq '.[].tagName' |
        { grep -E '^v[0-9]+\.[0-9]+\.[0-9]+-main\.[0-9]+$' || true; } |
        while IFS= read -r other; do
            if [ "$other" != "$tag" ] && [ "$(printf '%s\n%s\n' "${other#v}" "${tag#v}" | sort -V | head -n1)" = "${other#v}" ]; then
                echo "$other"
            fi
        done | sort -V -r
} | awk -v max="$MAX_LOOKS" 'NR <= max' )

for platform in darwin-aarch64 darwin-x86_64; do
    found=""
    for candidate in $candidates; do
        version=${candidate#v}
        have=$(gh release view "$candidate" --json assets --jq '.assets[].name')
        if grep -Fxq -- "manifest-$platform.json" <<< "$have"; then
            name="manifest-$platform.json"
        elif grep -Fxq -- "hq-$version-$platform.tar.gz" <<< "$have"; then
            # A release from before Mac builds were published apart.
            name=manifest.json
        else
            continue
        fi
        dir="$work/$platform/$candidate"
        mkdir -p "$dir"
        gh release download "$candidate" --dir "$dir" --pattern "$name"
        gh release download "$candidate" --dir "$dir" --pattern "$name.minisig"
        minisign -V -p "$pubkey" -m "$dir/$name" -x "$dir/$name.minisig" -q || die "$name of $candidate does not verify"
        [ "$(jq -r .version "$dir/$name")" = "$version" ] || die "$name of $candidate is for another version"
        jq -e --arg n "hq-$version-$platform.tar.gz" 'any(.artifacts[]; .name == $n)' "$dir/$name" > /dev/null || continue
        found=$candidate
        break
    done
    if [ -z "$found" ]; then
        echo "::warning::no release up to $tag has a $platform build; its stable pointer stays"
        continue
    fi
    pointer="channel-stable-$platform.json"
    bash "$here/channel.sh" --channel stable --repo "$GH_REPO" --manifest "$dir/$name" --manifest-name "$name" \
        --seq "$seq" --out "$work/$pointer"
    bash "$here/sign.sh" "$work/$pointer"
    files=("$work/$pointer" "$work/$pointer.minisig")
    [ ! -f "$work/$pointer.ecdsa" ] || files+=("$work/$pointer.ecdsa")
    gh release upload channel-stable "${files[@]}" --clobber
    echo "promote-mac.sh: $pointer now names $found"
done
