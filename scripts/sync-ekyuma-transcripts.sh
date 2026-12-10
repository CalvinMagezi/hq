#!/usr/bin/env bash
# Copies the Ekyuma engine's protocol transcripts for the tag pinned in crates/hq-cli/Cargo.toml into
# crates/hq-cli/tests/e2e_protocol/, after checking the release tarball against its SHA256SUMS.
#
#   scripts/sync-ekyuma-transcripts.sh           copy them in
#   scripts/sync-ekyuma-transcripts.sh --check   fail if the copies differ from the pinned tag
#
# Raising the tag is a pull request that runs this, so the engine's recorded replies and HQ's test
# always come from the same version.
set -euo pipefail
export LC_ALL=C

root=$(cd "$(dirname "$0")/.." && pwd)
dest="$root/crates/hq-cli/tests/e2e_protocol"
tag=$(sed -n 's/^ekyuma-tool = .*tag = "\(v[0-9][0-9.]*\)".*/\1/p' "$root/crates/hq-cli/Cargo.toml" | head -n1)
[ -n "$tag" ] || { echo "no ekyuma-tool tag in crates/hq-cli/Cargo.toml" >&2; exit 1; }
version=${tag#v}
base="https://github.com/CalvinMagezi/ekyuma/releases/download/$tag"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl -fsSL "$base/ekyuma-$version-src.tar.gz" -o "$work/src.tar.gz"
curl -fsSL "$base/SHA256SUMS" -o "$work/SHA256SUMS"
want=$(awk -v f="ekyuma-$version-src.tar.gz" '$2 == f { print $1 }' "$work/SHA256SUMS")
got=$(sha256sum "$work/src.tar.gz" | cut -d' ' -f1)
[ -n "$want" ] && [ "$want" = "$got" ] || { echo "tarball does not match SHA256SUMS" >&2; exit 1; }
mkdir "$work/x"
tar xzf "$work/src.tar.gz" -C "$work/x" --strip-components=1 "ekyuma-$version/conformance/protocol"

if [ "${1:-}" = "--check" ]; then
    diff -r "$work/x/conformance/protocol" "$dest" >/dev/null || {
        echo "tests/e2e_protocol differs from Ekyuma $tag; run scripts/sync-ekyuma-transcripts.sh" >&2
        exit 1
    }
    echo "transcripts match Ekyuma $tag"
else
    mkdir -p "$dest"
    cp "$work/x/conformance/protocol/"*.jsonl "$dest/"
    echo "copied transcripts from Ekyuma $tag"
fi
