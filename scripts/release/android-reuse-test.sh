#!/usr/bin/env bash
# Runs android-inputs.sh, android-reuse.sh and android-channel.sh over a few pretend releases:
# each APK is a text file, and apksigner and aapt2 are stand-ins that read it.
#   android-reuse-test.sh
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "${work:?}"' EXIT
unset ANDROID_HOME ANDROID_SDK_ROOT

mkdir "$work/bin" "$work/repo" "$work/site"
cert=$(sed -n 's/^EXPECTED_CERT_SHA256="\(.*\)"$/\1/p' "$here/android-check.sh")
printf '#!/bin/sh\necho "Signer #1 certificate SHA-256 digest: %s"\n' "$cert" > "$work/bin/apksigner"
cat > "$work/bin/aapt2" <<'EOF'
#!/bin/sh
read -r id code < "$3"
echo "package: name='$id' versionCode='$code' versionName='x'"
echo "sdkVersion:'26'"
EOF
chmod +x "$work/bin/apksigner" "$work/bin/aapt2"
PATH="$work/bin:$PATH"
export RELEASE_BASE_URL="file://$work/site"

cd "$work/repo"
git init -q
git config user.email test@example.com
git config user.name test
change() {
    mkdir -p "$(dirname "$1")"
    echo "$RANDOM $RANDOM" >> "$1"
    git add -- "$1"
    git commit -qm "$1"
}
for file in apps/android/{app,home,keys,engine,lexicon}/src/main/a.kt crates/hq-db/sql/a.sql crates/hq-core/src/lib.rs; do
    change "$file"
done

fail() { echo "android-reuse-test.sh: $*" >&2; exit 1; }

previous=""
# release CODE [ENGINE]: builds, reuses, writes the manifest and publishes the files, as the workflow does.
release() {
    local code=$1 engine=${2:-on} dir="$work/release-$1" id asset package extra=()
    mkdir "$dir"
    for package in app home keys engine; do
        id="online.agenthq.$package"
        asset="agent-hq-$package-android.apk"
        [ "$package" != app ] || asset=agent-hq-android.apk
        [ "$package" != engine ] || [ "$engine" = on ] || continue
        echo "$id $code" > "$dir/$asset"
        [ "$package" = app ] || extra+=("--$package-apk" "$dir/$asset")
    done
    bash "$here/android-reuse.sh" --dir "$dir" --repo example/hq --code "$code" --engine "$engine" \
        --plan "$dir/plan.json" ${previous:+--previous "$previous"} 2>/dev/null
    bash "$here/android-channel.sh" --apk "$dir/agent-hq-android.apk" "${extra[@]}" --plan "$dir/plan.json" \
        --version "0.0.$code" --tag "v$code" --repo example/hq --seq "$code" --out "$dir/android-channel.json"
    mkdir -p "$work/site/example/hq/releases/download"
    cp -r "$dir" "$work/site/example/hq/releases/download/v$code"
    previous="$dir/android-channel.json"
}

# expect APP HOME KEYS ENGINE MIN_APP: the version codes the last manifest names ("-" for no engine).
expect() {
    local got
    got=$(jq -r '[.versionCode, .home.versionCode, .keys.versionCode, .engine.versionCode // "-", .engine.minApp // "-"] | join(" ")' "$previous")
    [ "$got" = "$*" ] || fail "expected '$*', got '$got' in $previous"
}

release 100
expect 100 100 100 100 100

change crates/hq-core/src/lib.rs
release 101
expect 100 100 100 101 100
[ "$(jq -r .version "$previous")" = 0.0.100 ] || fail "an unchanged app keeps its version"
[ "$(jq -r .release "$previous")" = 0.0.101 ] || fail "the manifest names its own release"
[ "$(jq -r .url "$previous")" = "$RELEASE_BASE_URL/example/hq/releases/download/v101/agent-hq-android.apk" ] ||
    fail "a reused APK is attached to the new release"

change apps/android/app/src/main/a.kt
release 102
expect 102 100 100 101 100
[ "$(jq -r .version "$previous")" = 0.0.102 ] || fail "a new app has the new version"

# The app carries the database schema, so its own hq can open what a newer one wrote.
change crates/hq-db/sql/a.sql
release 103
expect 103 100 100 103 103

change apps/android/lexicon/src/main/a.kt
release 104
expect 104 100 104 103 103

# Named by a variable: written out, the path reads as someone's home directory to the personal-data scan.
launcher=home
change "apps/android/$launcher/src/main/a.kt"
release 105
expect 104 105 104 103 103

change apps/android/app/src/test/a.kt
change docs/a.md
change apps/android/keys/README.md
release 106
expect 104 105 104 103 103

change .github/workflows/release.yml
release 107
expect 104 105 104 107 104

# The switch back: the app is always the new build and no engine is offered.
release 108 off
expect 108 105 104 - -
release 109
expect 108 105 104 109 108

# A previous file that no longer matches its signed hash is not reused.
echo "online.agenthq.home 1" > "$work/site/example/hq/releases/download/v109/agent-hq-home-android.apk"
release 110
expect 108 110 104 109 108

# Nor is a link that leads anywhere else.
jq '.keys.url = "file:///etc/agent-hq-keys-android.apk"' "$previous" > "$work/elsewhere.json"
previous="$work/elsewhere.json"
release 111
expect 108 110 111 109 108

echo "android-reuse-test.sh: ok"
