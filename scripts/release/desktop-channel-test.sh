#!/usr/bin/env bash
# Tests desktop-channel.sh with fake tarballs and a fake manifest. No network, no key.
# Run: bash scripts/release/desktop-channel-test.sh
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT

version=0.9.1-main.42
tag=v$version
sha=$(printf 'a%.0s' $(seq 40))
hq_sha=$(printf 'b%.0s' $(seq 64))
app="$t/hq-desktop-$version-darwin-aarch64.tar.gz"
echo "pretend app" > "$app"
manifest() {
    jq -n --arg v "${1:-$version}" --arg s "${2:-$sha}" --arg n "${3:-hq-$version-darwin-aarch64.tar.gz}" --arg h "$hq_sha" \
        '{schema: 1, version: $v, git_sha: $s, artifacts: [
            {name: ("hq-" + $v + "-linux-x86_64.tar.gz"), sha256: $h, size: 10},
            {name: $n, sha256: $h, size: 46137344}]}' > "$t/manifest.json"
}
run() {
    bash "$here/desktop-channel.sh" --app-tar "$app" --manifest "$t/manifest.json" --version "$version" --tag "$tag" \
        --repo acme/hq --git-sha "$sha" --seq 1700000000 --out "$t/out.json" "$@"
}
fails=0
ok() { if "$@" > /dev/null 2>&1; then echo "ok   $*"; else echo "FAIL $*" >&2; fails=$((fails + 1)); fi; }
no() { if "$@" > /dev/null 2>&1; then echo "FAIL (should refuse) $*" >&2; fails=$((fails + 1)); else echo "ok   refused: $*"; fi; }
is() { if [ "$1" = "$2" ]; then echo "ok   $3"; else echo "FAIL $3: got '$1', want '$2'" >&2; fails=$((fails + 1)); fi; }

manifest
ok run
is "$(jq -r .tag "$t/out.json")" "$tag" "tag"
is "$(jq -r .seq "$t/out.json")" 1700000000 "seq"
is "$(jq -r .hq.sha256 "$t/out.json")" "$hq_sha" "hq hash copied from the manifest"
is "$(jq -r .hq.size "$t/out.json")" 46137344 "hq size copied from the manifest"
is "$(jq -r .hq.url "$t/out.json")" "https://github.com/acme/hq/releases/download/$tag/hq-$version-darwin-aarch64.tar.gz" "hq url"
want_app=$( (sha256sum "$app" 2> /dev/null || shasum -a 256 "$app") | cut -d' ' -f1)
is "$(jq -r .app.sha256 "$t/out.json")" "$want_app" "app hash is the file's"
is "$(jq -r .app.url "$t/out.json")" "https://github.com/acme/hq/releases/download/$tag/hq-desktop-$version-darwin-aarch64.tar.gz" "app url"

intel_app="$t/hq-desktop-$version-darwin-x86_64.tar.gz"
cp "$app" "$intel_app"
no run --arch x86_64
no run --arch arm64
no run --arch x86_64 --app-tar "$intel_app"
manifest "$version" "$sha" "hq-$version-darwin-x86_64.tar.gz"
ok run --arch x86_64 --app-tar "$intel_app"
is "$(jq -r .schema "$t/out.json")" 1 "Intel schema"
is "$(jq -r .hq.url "$t/out.json")" "https://github.com/acme/hq/releases/download/$tag/hq-$version-darwin-x86_64.tar.gz" "Intel hq url"
is "$(jq -r .app.url "$t/out.json")" "https://github.com/acme/hq/releases/download/$tag/$(basename "$intel_app")" "Intel app url"
no run --app-tar "$intel_app"

manifest 0.9.1-main.41
no run
manifest "$version" "$(printf 'c%.0s' $(seq 40))"
no run
manifest "$version" "$sha" "hq-$version-darwin-x86_64.tar.gz"
no run
manifest
no bash "$here/desktop-channel.sh" --app-tar "$app" --manifest "$t/manifest.json" --version "$version" --tag v0.9.1-main.43 \
    --repo acme/hq --git-sha "$sha" --seq 1 --out "$t/out.json"
no bash "$here/desktop-channel.sh" --app-tar "$app" --manifest "$t/manifest.json" --version "$version" --tag "$tag" \
    --repo acme/hq --git-sha "$sha" --seq soon --out "$t/out.json"
cp "$app" "$t/AgentHQ.tar.gz"
no bash "$here/desktop-channel.sh" --app-tar "$t/AgentHQ.tar.gz" --manifest "$t/manifest.json" --version "$version" --tag "$tag" \
    --repo acme/hq --git-sha "$sha" --seq 1 --out "$t/out.json"

[ "$fails" -eq 0 ] || { echo "$fails failed" >&2; exit 1; }
echo "all passed"
