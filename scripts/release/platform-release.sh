#!/usr/bin/env bash
# Adds one platform that is published apart (a Mac) to a release that is already out:
#   platform-release.sh --manifest FILE --platform darwin-<arch> --bin PATH --out DIR
# Writes DIR/hq-<V>-<platform>.tar.gz and DIR/manifest-<platform>.json, which is the release's
# manifest plus that one artifact. The release's own manifest is never changed, so nothing that
# already points at it breaks. The caller checks FILE's signature first and signs what this writes.
# Format: docs/UPDATE_SYSTEM.md, "Mac builds".
set -euo pipefail

manifest="" platform="" bin="" out=""
die() { echo "platform-release.sh: $*" >&2; exit 1; }
while [ $# -gt 0 ]; do
    [ $# -ge 2 ] || die "missing value for $1"
    case "$1" in
        --manifest) manifest=$2 ;;
        --platform) platform=$2 ;;
        --bin) bin=$2 ;;
        --out) out=$2 ;;
        *) die "unknown argument $1" ;;
    esac
    shift 2
done
[ -f "$manifest" ] && [ -n "$platform" ] && [ -f "$bin" ] && [ -n "$out" ] ||
    die "usage: platform-release.sh --manifest FILE --platform darwin-<arch> --bin PATH --out DIR"
[[ "$platform" =~ ^darwin-(x86_64|aarch64)$ ]] || die "only Mac platforms are published apart, got '$platform'"
command -v jq > /dev/null || die "jq is required"
# shellcheck source=scripts/release/lib.sh
. "$(dirname "$0")/lib.sh"

[ "$(jq -r .schema "$manifest")" = 1 ] || die "manifest schema is not 1"
version=$(jq -er .version "$manifest")
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.-]+)?$ ]] || die "version '$version' is not semver"
name="hq-$version-$platform.tar.gz"
[ "$(jq --arg n "$name" '[.artifacts[] | select(.name == $n)] | length' "$manifest")" = 0 ] ||
    die "the release already carries $name"
check_binary "$platform" "$bin"

mkdir -p "$out"
out=$(cd "$out" && pwd)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
pack_hq "$bin" "$stage" "$out/$name"
jq --arg n "$name" --arg h "$(sha256 "$out/$name")" --argjson s "$(size "$out/$name")" \
    '.artifacts += [{name: $n, sha256: $h, size: $s}]' "$manifest" > "$out/manifest-$platform.json"
echo "platform-release.sh: wrote $name manifest-$platform.json to $out"
