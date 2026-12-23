#!/usr/bin/env bash
# Attaches one Mac architecture to a release that is already out, and moves the Mac's pointers to
# it. Run from the repository root by release-mac.yml:
#   publish-mac.sh --tag vX.Y.Z-main.N --platform darwin-<arch> --bin PATH --work DIR [--app TARBALL]
# Needs GH_REPO, a `gh` that can write releases, and sign.sh's signing variables. --app is the Mac
# app's tarball; without it only `hq` is published.
#
# Safe to run again: an asset the release already has is reused, never replaced, and a pointer
# only ever moves forward, so a late run of an older release changes nothing for anyone.
set -euo pipefail

tag="" platform="" bin="" work="" app=""
die() { echo "publish-mac.sh: $*" >&2; exit 1; }
while [ $# -gt 0 ]; do
    [ $# -ge 2 ] || die "missing value for $1"
    case "$1" in
        --tag) tag=$2 ;;
        --platform) platform=$2 ;;
        --bin) bin=$2 ;;
        --work) work=$2 ;;
        --app) app=$2 ;;
        *) die "unknown argument $1" ;;
    esac
    shift 2
done
[ -n "$tag" ] && [ -n "$platform" ] && [ -f "$bin" ] && [ -n "$work" ] && [ -n "${GH_REPO:-}" ] ||
    die "usage: GH_REPO=... publish-mac.sh --tag TAG --platform darwin-<arch> --bin PATH --work DIR [--app TARBALL]"
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+-main\.([0-9]+)$ ]] || die "'$tag' is not a main release tag"
number=${BASH_REMATCH[1]}
[[ "$platform" =~ ^darwin-(x86_64|aarch64)$ ]] || die "unexpected platform '$platform'"
arch=${platform#darwin-}
version=${tag#v}
here=$(cd "$(dirname "$0")" && pwd)
pubkey=release/minisign.pub

rm -rf "$work"
mkdir -p "$work/release" "$work/out" "$work/current"
verified() { minisign -V -p "$pubkey" -m "$1" -x "$1.minisig" -q || die "$(basename "$1") does not verify"; }
assets_of() { gh release view "$1" --json assets --jq '.assets[].name'; }
fetch() { # tag, directory, asset names
    local from=$1 dir=$2 name
    shift 2
    for name in "$@"; do gh release download "$from" --dir "$dir" --pattern "$name" --clobber; done
}

fetch "$tag" "$work/release" manifest.json manifest.json.minisig
verified "$work/release/manifest.json"
[ "$(jq -r .version "$work/release/manifest.json")" = "$version" ] || die "the manifest of $tag is not for $version"
have=$(assets_of "$tag")
has() { grep -Fxq -- "$1" <<< "$have"; }

# The architecture's own manifest and hq tarball.
own="manifest-$platform.json"
if has "$own" && has "$own.minisig"; then
    fetch "$tag" "$work/out" "$own" "$own.minisig"
    verified "$work/out/$own"
else
    bash "$here/platform-release.sh" --manifest "$work/release/manifest.json" --platform "$platform" --bin "$bin" --out "$work/out"
    bash "$here/sign.sh" "$work/out/$own"
    files=("$work/out/hq-$version-$platform.tar.gz" "$work/out/$own" "$work/out/$own.minisig")
    [ ! -f "$work/out/$own.ecdsa" ] || files+=("$work/out/$own.ecdsa")
    # --clobber only for what an earlier run left half done: nothing names these files yet.
    gh release upload "$tag" "${files[@]}" --clobber
fi

# The pointer `hq update`, install.sh and npx read on a Mac.
if ! assets_of channel-main > "$work/current/assets"; then die "cannot read channel-main"; fi
pointer="channel-main-$platform.json"
seq=$((number * 1000 + 1))
current_seq=0
if grep -Fxq -- "$pointer" "$work/current/assets"; then
    fetch channel-main "$work/current" "$pointer"
    current_seq=$(jq -r '.seq // 0' "$work/current/$pointer")
fi
if [ "$seq" -gt "$current_seq" ]; then
    bash "$here/channel.sh" --channel main --repo "$GH_REPO" --manifest "$work/out/$own" --manifest-name "$own" \
        --seq "$seq" --out "$work/out/$pointer"
    bash "$here/sign.sh" "$work/out/$pointer"
    files=("$work/out/$pointer" "$work/out/$pointer.minisig")
    [ ! -f "$work/out/$pointer.ecdsa" ] || files+=("$work/out/$pointer.ecdsa")
    gh release upload channel-main "${files[@]}" --clobber
else
    echo "publish-mac.sh: $pointer already names a newer release; leaving it"
fi

[ -n "$app" ] || exit 0

# The app's own update description, which pins the app and the hq above.
description=desktop-channel.json
[ "$arch" = aarch64 ] || description="desktop-channel-$arch.json"
if has "$description" && has "$description.minisig"; then
    fetch "$tag" "$work/out" "$description" "$description.minisig"
    verified "$work/out/$description"
else
    bash "$here/desktop-channel.sh" --app-tar "$app" --manifest "$work/out/$own" --version "$version" --tag "$tag" \
        --repo "$GH_REPO" --git-sha "$(jq -er .git_sha "$work/release/manifest.json")" --seq "$(date -u +%s)" \
        --arch "$arch" --out "$work/out/$description"
    bash "$here/sign.sh" "$work/out/$description"
    verified "$work/out/$description"
    gh release upload "$tag" "$app" "$work/out/$description" "$work/out/$description.minisig" --clobber
fi

current_number=0
if grep -Fxq -- "$description" "$work/current/assets"; then
    fetch channel-main "$work/current" "$description"
    current=$(jq -r .version "$work/current/$description")
    current_number=${current##*.}
    [[ "$current_number" =~ ^[0-9]+$ ]] || current_number=0
fi
if [ "$number" -ge "$current_number" ]; then
    gh release upload channel-main "$work/out/$description" "$work/out/$description.minisig" --clobber
else
    echo "publish-mac.sh: $description already names a newer release; leaving it"
fi
