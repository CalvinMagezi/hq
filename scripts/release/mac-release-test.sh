#!/usr/bin/env bash
# Tests the Mac half of a release: publish-mac.sh, promote-mac.sh and what they leave on the
# releases. A fake `gh` keeps releases as folders and a fake `minisign` signs with a hash. No
# network, no key. Run from anywhere: bash scripts/release/mac-release-test.sh
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
export FAKE_RELEASES="$t/releases" GH_REPO=acme/hq MINISIGN_KEY=test
unset MINISIGN_PASSWORD FALLBACK_SIGNING_KEY || true
mkdir -p "$t/bin" "$FAKE_RELEASES/channel-main" "$FAKE_RELEASES/channel-stable" "$t/repo/release"
: > "$t/repo/release/minisign.pub"
cd "$t/repo"

cat > "$t/bin/gh" <<'GH'
#!/usr/bin/env bash
set -euo pipefail
[ "$1" = release ] || exit 9
verb=$2; shift 2
case "$verb" in
    list) ls "$FAKE_RELEASES" ;;
    view) ls "$FAKE_RELEASES/$1" ;;
    download)
        tag=$1 dir="" pattern=""; shift
        while [ $# -gt 0 ]; do case "$1" in --dir) dir=$2; shift 2 ;; --pattern) pattern=$2; shift 2 ;; *) shift ;; esac; done
        mkdir -p "$dir"; cp "$FAKE_RELEASES/$tag/$pattern" "$dir/$pattern" ;;
    upload)
        tag=$1; shift
        clobber=0; for a in "$@"; do [ "$a" != --clobber ] || clobber=1; done
        for f in "$@"; do
            [ "$f" != --clobber ] || continue
            to="$FAKE_RELEASES/$tag/$(basename "$f")"
            [ "$clobber" = 1 ] || [ ! -e "$to" ] || { echo "asset exists: $to" >&2; exit 1; }
            cp "$f" "$to"
        done ;;
    *) exit 9 ;;
esac
GH
cat > "$t/bin/minisign" <<'MS'
#!/usr/bin/env bash
set -euo pipefail
mode="" file="" sig=""
while [ $# -gt 0 ]; do
    case "$1" in -S | -V) mode=$1; shift ;; -m) file=$2; shift 2 ;; -x) sig=$2; shift 2 ;; -s | -p | -t) shift 2 ;; *) shift ;; esac
done
sum=$(sha256sum "$file" | cut -d' ' -f1)
if [ "$mode" = -S ]; then echo "$sum" > "$sig"; else [ "$(cat "$sig")" = "$sum" ]; fi
MS
chmod +x "$t/bin/gh" "$t/bin/minisign"
export PATH="$t/bin:$PATH"

fail() { echo "mac-release-test: $*" >&2; exit 1; }
# A release as release.yml leaves it: a signed manifest with the Linux builds only.
release() { # number, extra artifact names...
    local n=$1 version="0.9.1-main.$1" name list
    shift
    mkdir -p "$FAKE_RELEASES/v$version"
    list=$(for name in "hq-$version-linux-x86_64.tar.gz" "$@"; do
        jq -n --arg n "$name" '{name: $n, sha256: ("a" * 64), size: 1}'
    done | jq -s .)
    jq -n --arg v "$version" --argjson a "$list" \
        '{schema: 1, version: $v, git_sha: ("b" * 40), channel: "main", built_at: "2026-01-01T00:00:00Z", min_updater_version: "0.9.0", requires_db_snapshot: false, artifacts: $a}' \
        > "$FAKE_RELEASES/v$version/manifest.json"
    minisign -S -m "$FAKE_RELEASES/v$version/manifest.json" -x "$FAKE_RELEASES/v$version/manifest.json.minisig"
}
# Stand-in Mac binary: only the header package.sh checks.
printf '\xcf\xfa\xed\xfe\x0c\x00\x00\x01rest' > "$t/hq-arm"
app_for() { echo "app $1" > "$t/hq-desktop-0.9.1-main.$1-darwin-aarch64.tar.gz"; echo "$t/hq-desktop-0.9.1-main.$1-darwin-aarch64.tar.gz"; }
publish() { bash "$here/publish-mac.sh" --tag "v0.9.1-main.$1" --platform darwin-aarch64 --bin "$t/hq-arm" --work "$t/work" "${@:2}" > /dev/null; }
pointed() { jq -r .version "$FAKE_RELEASES/$1"; }

release 5
release 7
release 9
cp "$FAKE_RELEASES/v0.9.1-main.7/manifest.json" "$t/before.json"

publish 7 --app "$(app_for 7)"
r="$FAKE_RELEASES/v0.9.1-main.7"
cmp -s "$t/before.json" "$r/manifest.json" || fail "the release's own manifest changed"
for f in hq-0.9.1-main.7-darwin-aarch64.tar.gz manifest-darwin-aarch64.json manifest-darwin-aarch64.json.minisig \
    hq-desktop-0.9.1-main.7-darwin-aarch64.tar.gz desktop-channel.json desktop-channel.json.minisig; do
    [ -f "$r/$f" ] || fail "$f was not attached to the release"
done
p="$FAKE_RELEASES/channel-main/channel-main-darwin-aarch64.json"
[ "$(jq -r .manifest_url "$p")" = "https://github.com/acme/hq/releases/download/v0.9.1-main.7/manifest-darwin-aarch64.json" ] || fail "the pointer names the wrong manifest"
[ "$(jq -r .manifest_sha256 "$p")" = "$(sha256sum "$r/manifest-darwin-aarch64.json" | cut -d' ' -f1)" ] || fail "the pointer pins other bytes"
[ "$(jq -r .seq "$p")" = 7001 ] || fail "unexpected seq"
jq -e '.artifacts | map(.name) | index("hq-0.9.1-main.7-linux-x86_64.tar.gz") and index("hq-0.9.1-main.7-darwin-aarch64.tar.gz")' \
    "$r/manifest-darwin-aarch64.json" > /dev/null || fail "the Mac manifest lacks an artifact"
[ "$(jq -r .hq.sha256 "$r/desktop-channel.json")" = "$(sha256sum "$r/hq-0.9.1-main.7-darwin-aarch64.tar.gz" | cut -d' ' -f1)" ] || fail "the app description pins another hq"
[ "$(pointed channel-main/desktop-channel.json)" = 0.9.1-main.7 ] || fail "the app channel was not moved"

# Running it again replaces nothing.
cp "$r/manifest-darwin-aarch64.json" "$t/first.json"
printf '\xcf\xfa\xed\xfe\x0c\x00\x00\x01other' > "$t/hq-arm"
publish 7 --app "$(app_for 7)"
cmp -s "$t/first.json" "$r/manifest-darwin-aarch64.json" || fail "a second run replaced a published manifest"

# A late run of an older release leaves the pointers alone.
publish 5 --app "$(app_for 5)"
[ -f "$FAKE_RELEASES/v0.9.1-main.5/manifest-darwin-aarch64.json" ] || fail "the older release got nothing"
[ "$(pointed channel-main/channel-main-darwin-aarch64.json)" = 0.9.1-main.7 ] || fail "the pointer went backwards"
[ "$(pointed channel-main/desktop-channel.json)" = 0.9.1-main.7 ] || fail "the app channel went backwards"

# An app that did not build still gets its hq out, and the app channel stays.
publish 9
[ "$(pointed channel-main/channel-main-darwin-aarch64.json)" = 0.9.1-main.9 ] || fail "hq without an app was not published"
[ "$(pointed channel-main/desktop-channel.json)" = 0.9.1-main.7 ] || fail "the app channel moved without an app"

# Promotion: the newest build up to the promoted release, whichever release that is.
release 8
promote() { bash "$here/promote-mac.sh" --tag "v0.9.1-main.$1" --seq "$2" --work "$t/promote" > "$t/promote.log"; }
promote 8 1001
[ "$(pointed channel-stable/channel-stable-darwin-aarch64.json)" = 0.9.1-main.7 ] || fail "stable did not take the newest Mac build up to the promoted release"
[ "$(jq -r .channel "$FAKE_RELEASES/channel-stable/channel-stable-darwin-aarch64.json")" = stable ] || fail "wrong channel"
[ ! -e "$FAKE_RELEASES/channel-stable/channel-stable-darwin-x86_64.json" ] || fail "made an Intel pointer out of nothing"
grep -q "darwin-x86_64" "$t/promote.log" || fail "did not say that Intel has no build"
# A release from before the split carries its Mac build in manifest.json.
release 3 hq-0.9.1-main.3-darwin-x86_64.tar.gz
: > "$FAKE_RELEASES/v0.9.1-main.3/hq-0.9.1-main.3-darwin-x86_64.tar.gz"
promote 8 2001
[ "$(jq -r .manifest_url "$FAKE_RELEASES/channel-stable/channel-stable-darwin-x86_64.json")" = \
    "https://github.com/acme/hq/releases/download/v0.9.1-main.3/manifest.json" ] || fail "did not use a release from before the split"
echo "mac release: all cases passed"
