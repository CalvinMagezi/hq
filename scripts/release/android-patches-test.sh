#!/usr/bin/env bash
# Runs android-patches.sh over a few pretend releases: each APK is a text file and the patch tool a stand-in.
#   android-patches-test.sh
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "${work:?}"' EXIT
export RELEASE_BASE_URL="file://$work/site"
releases="$work/site/example/hq/releases/download"
fail() { echo "android-patches-test.sh: $*" >&2; exit 1; }

printf '#!/bin/sh\n[ "$1" = diff ] && echo "patch $(cat "$2")" | cut -c1-12 > "$4"\n' > "$work/tool"
chmod +x "$work/tool"

# release CODE APP_CODE: a release whose app is APP_CODE (an older one when the app did not change).
release() {
    local code=$1 app=$2 dir="$releases/v$1" name sum
    mkdir -p "$dir"
    for name in agent-hq-android agent-hq-engine-android; do
        local of=$code
        [ "$name" != agent-hq-android ] || of=$app
        printf '%s %s %0100d\n' "$name" "$of" 0 > "$dir/$name.apk"
    done
    jq -n --arg base "$RELEASE_BASE_URL/example/hq/releases/download/v$code" --argjson app "$app" --argjson code "$code" \
        --arg a "$(sha256sum "$dir/agent-hq-android.apk" | cut -d' ' -f1)" \
        --arg e "$(sha256sum "$dir/agent-hq-engine-android.apk" | cut -d' ' -f1)" \
        '{versionCode:$app, url:($base + "/agent-hq-android.apk"), sha256:$a, seq:$code,
          engine:{versionCode:$code, url:($base + "/agent-hq-engine-android.apk"), sha256:$e, minApp:1}}' \
        > "$dir/android-channel.json"
}

release 10 10
release 11 10
release 12 12
release 13 13
printf 'v12\nv11\nv10\n' > "$work/tags"

bash "$here/android-patches.sh" make --repo example/hq --manifest "$releases/v13/android-channel.json" \
    --tags "$work/tags" --out "$work/out" --tool "$work/tool" --count 2 > /dev/null
got=$(cd "$work/out" && ls | tr '\n' ' ')
want="agent-hq-android.from-10.patch agent-hq-android.from-12.patch agent-hq-engine-android.from-11.patch agent-hq-engine-android.from-12.patch "
[ "$got" = "$want" ] || fail "made $got"

# Further back only some versions get one: of seven earlier versions, the fifth and seventh do not.
for code in 14 15 16 17 18; do release "$code" "$code"; done
printf 'v17\nv16\nv15\nv14\nv13\nv12\nv10\n' > "$work/far"
bash "$here/android-patches.sh" make --repo example/hq --manifest "$releases/v18/android-channel.json" \
    --tags "$work/far" --out "$work/spread" --tool "$work/tool" > /dev/null
got=$(cd "$work/spread" && ls agent-hq-android.* | sed 's/.*from-//; s/.patch//' | tr '\n' ' ')
[ "$got" = "12 14 15 16 17 " ] || fail "spread made patches from $got"

merge() {
    bash "$here/android-patches.sh" merge --current "$1" --manifest "$releases/v13/android-channel.json" \
        --repo example/hq --tag v13 --dir "$work/out" --seq 99 --out "$work/new.json"
}
jq '.withdrawn = [11]' "$releases/v13/android-channel.json" > "$work/current.json"
merge "$work/current.json"
jq -e '.seq == 99 and .withdrawn == [11] and (.patches | map(.from) | sort) == [10, 12]
    and (.engine.patches | map(.from) | sort) == [11, 12] and .engine.minApp == 1
    and (.patches[0].url | endswith("/v13/agent-hq-android.from-10.patch")) and (.patches[0].sha256 | length) == 64' \
    "$work/new.json" > /dev/null || fail "merged manifest is wrong: $(cat "$work/new.json")"

status=0
merge "$releases/v12/android-channel.json" 2>/dev/null || status=$?
[ "$status" = 3 ] || fail "patches were added to a newer manifest's APKs (exit $status)"
echo "android-patches-test.sh: ok"
