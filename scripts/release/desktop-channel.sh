#!/usr/bin/env bash
# Writes the Mac desktop update description the app reads (signed afterwards with sign.sh):
#   desktop-channel.sh --app-tar FILE --manifest FILE --version V --tag TAG --repo OWNER/REPO
#                      --git-sha SHA --seq N --out FILE [--arch aarch64|x86_64]
# One signed file pins both downloads a desktop update makes: the app tarball (hashed here) and the
# matching Mac `hq` tarball, whose name, hash and size are copied from the release manifest. The
# caller checks the manifest's own signature first; this script refuses a manifest that is not for
# this version and commit, or has no build for the requested architecture. --seq must rise
# with every description.
# Field shapes: docs/DESKTOP.md, "Updates".
set -euo pipefail

app_tar="" manifest="" version="" tag="" repo="" sha="" seq="" out="" arch=aarch64
while [ $# -gt 0 ]; do
    [ $# -ge 2 ] || { echo "desktop-channel.sh: missing value for $1" >&2; exit 2; }
    case "$1" in
        --app-tar) app_tar=$2 ;;
        --manifest) manifest=$2 ;;
        --version) version=$2 ;;
        --tag) tag=$2 ;;
        --repo) repo=$2 ;;
        --git-sha) sha=$2 ;;
        --seq) seq=$2 ;;
        --arch) arch=$2 ;;
        --out) out=$2 ;;
        *) echo "desktop-channel.sh: unknown argument $1" >&2; exit 2 ;;
    esac
    shift 2
done
[ -f "$app_tar" ] && [ -f "$manifest" ] && [ -n "$version" ] && [ -n "$tag" ] && [ -n "$repo" ] && [ -n "$sha" ] &&
    [ -n "$seq" ] && [ -n "$out" ] ||
    { echo "usage: desktop-channel.sh --app-tar FILE --manifest FILE --version V --tag TAG --repo OWNER/REPO --git-sha SHA --seq N --out FILE [--arch aarch64|x86_64]" >&2; exit 2; }
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || { echo "desktop-channel.sh: bad repo" >&2; exit 2; }
[[ "$tag" =~ ^v[0-9A-Za-z._-]+$ ]] || { echo "desktop-channel.sh: bad tag" >&2; exit 2; }
[ "$tag" = "v$version" ] || { echo "desktop-channel.sh: tag $tag is not v$version" >&2; exit 2; }
[[ "$sha" =~ ^[0-9a-f]{40}$ ]] || { echo "desktop-channel.sh: git sha must be 40 lowercase hex" >&2; exit 2; }
[[ "$seq" =~ ^[0-9]+$ ]] || { echo "desktop-channel.sh: seq must be a whole number" >&2; exit 2; }
case "$arch" in
    aarch64|x86_64) ;;
    *) echo "desktop-channel.sh: unsupported architecture $arch" >&2; exit 2 ;;
esac
app_name=$(basename "$app_tar")
[ "$app_name" = "hq-desktop-$version-darwin-$arch.tar.gz" ] ||
    { echo "desktop-channel.sh: the app tarball must be named hq-desktop-$version-darwin-$arch.tar.gz" >&2; exit 2; }

# The manifest must describe this very release.
[ "$(jq -r '.schema' "$manifest")" = 1 ] || { echo "desktop-channel.sh: manifest schema is not 1" >&2; exit 1; }
[ "$(jq -r '.version' "$manifest")" = "$version" ] || { echo "desktop-channel.sh: manifest is not for $version" >&2; exit 1; }
[ "$(jq -r '.git_sha' "$manifest")" = "$sha" ] || { echo "desktop-channel.sh: manifest is not for commit $sha" >&2; exit 1; }
hq_name="hq-$version-darwin-$arch.tar.gz"
hq_entry=$(jq -c --arg n "$hq_name" '[.artifacts[] | select(.name == $n)] | if length == 1 then .[0] else empty end' "$manifest")
[ -n "$hq_entry" ] || { echo "desktop-channel.sh: the manifest has no $hq_name, so there is no Mac update in this release" >&2; exit 1; }
[[ "$(jq -r '.sha256' <<< "$hq_entry")" =~ ^[0-9a-f]{64}$ ]] || { echo "desktop-channel.sh: bad sha256 for $hq_name" >&2; exit 1; }

if command -v sha256sum > /dev/null; then app_sha=$(sha256sum "$app_tar" | cut -d' ' -f1); else app_sha=$(shasum -a 256 "$app_tar" | cut -d' ' -f1); fi
app_size=$(wc -c < "$app_tar" | tr -d ' ')
base=${RELEASE_BASE_URL:-https://github.com}
download="$base/$repo/releases/download/$tag"
issued=$(date -u +%Y-%m-%dT%H:%M:%SZ)

jq -n --arg version "$version" --arg tag "$tag" --arg sha "$sha" --argjson seq "$seq" --arg issued "$issued" \
    --arg app_name "$app_name" --arg app_url "$download/$app_name" --arg app_sha "$app_sha" --argjson app_size "$app_size" \
    --arg dl "$download" --argjson hq "$hq_entry" \
    '{schema: 1, version: $version, tag: $tag, git_sha: $sha, seq: $seq, issued_at: $issued,
      app: {name: $app_name, url: $app_url, sha256: $app_sha, size: $app_size},
      hq: {name: $hq.name, url: ($dl + "/" + $hq.name), sha256: $hq.sha256, size: $hq.size}}' > "$out"
