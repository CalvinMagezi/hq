#!/usr/bin/env bash
# Writes the Android update manifest the in-app updater reads (signed afterwards with sign.sh):
#   android-channel.sh --apk FILE --version V --tag TAG --repo OWNER/REPO --out FILE --seq N
#                      [--home-apk FILE] [--keys-apk FILE] [--engine-apk FILE] [--plan FILE]
#                      [--rollout 0-100] [--urgent true|false] [--withdrawn CODE,CODE]
#                      [--notes LANG --note LINE [--note LINE [--note LINE]]]
# The APK is checked first (release key, app id), then described by what it says about itself, so the
# manifest cannot disagree with the file it names. Field shapes: docs/plans/ux-run/resolutions.md D-3.
# --plan is what android-reuse.sh wrote: it records what each APK was built from, keeps the version of an app
# that did not change, and names the oldest app the engine runs with. --engine-apk needs it.
# --seq must rise with every signed manifest (release, promote, withdraw use the signing time).
set -euo pipefail

MAX_NOTES=3
MAX_NOTE_CHARS=120

apk="" home_apk="" keys_apk="" engine_apk="" plan="" version="" tag="" repo="" out="" seq="" rollout=100 urgent=false withdrawn="" notes_lang="en"
notes=()
while [ $# -gt 0 ]; do
    [ $# -ge 2 ] || { echo "android-channel.sh: missing value for $1" >&2; exit 2; }
    case "$1" in
        --apk) apk=$2 ;;
        --home-apk|--keys-apk)
            [ -f "$2" ] || { echo "android-channel.sh: $1 must name an APK file" >&2; exit 2; }
            if [ "$1" = --home-apk ]; then home_apk=$2; else keys_apk=$2; fi
            ;;
        --engine-apk)
            [ -f "$2" ] || { echo "android-channel.sh: $1 must name an APK file" >&2; exit 2; }
            engine_apk=$2 ;;
        --plan)
            [ -f "$2" ] || { echo "android-channel.sh: $1 must name a file" >&2; exit 2; }
            plan=$2 ;;
        --version) version=$2 ;;
        --tag) tag=$2 ;;
        --repo) repo=$2 ;;
        --out) out=$2 ;;
        --seq) seq=$2 ;;
        --rollout) rollout=$2 ;;
        --urgent) urgent=$2 ;;
        --withdrawn) withdrawn=$2 ;;
        --notes) notes_lang=$2 ;;
        --note) notes+=("$2") ;;
        *) echo "android-channel.sh: unknown argument $1" >&2; exit 2 ;;
    esac
    shift 2
done
[ -f "$apk" ] && [ -n "$version" ] && [ -n "$tag" ] && [ -n "$repo" ] && [ -n "$out" ] && [ -n "$seq" ] ||
    { echo "usage: android-channel.sh --apk FILE --version V --tag TAG --repo OWNER/REPO --out FILE --seq N [--home-apk FILE] [--keys-apk FILE] [--rollout N] [--urgent B] [--withdrawn CODES] [--notes LANG --note LINE...]" >&2; exit 2; }
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || { echo "android-channel.sh: bad repo" >&2; exit 2; }
[[ "$tag" =~ ^v[0-9A-Za-z._-]+$ ]] || { echo "android-channel.sh: bad tag" >&2; exit 2; }
[[ "$seq" =~ ^[0-9]+$ ]] || { echo "android-channel.sh: seq must be a whole number" >&2; exit 2; }
[[ "$rollout" =~ ^[0-9]+$ ]] && [ "$rollout" -le 100 ] || { echo "android-channel.sh: rollout is 0 to 100" >&2; exit 2; }
[[ "$urgent" =~ ^(true|false)$ ]] || { echo "android-channel.sh: urgent is true or false" >&2; exit 2; }
[[ -z "$withdrawn" || "$withdrawn" =~ ^[0-9]+(,[0-9]+)*$ ]] || { echo "android-channel.sh: withdrawn is versionCodes separated by commas" >&2; exit 2; }
[[ "$notes_lang" =~ ^[a-z]{2,3}(-[A-Za-z0-9]+)?$ ]] || { echo "android-channel.sh: bad notes language" >&2; exit 2; }
[ "${#notes[@]}" -le "$MAX_NOTES" ] || { echo "android-channel.sh: at most $MAX_NOTES notes" >&2; exit 2; }
for line in ${notes[@]+"${notes[@]}"}; do
    [ "${#line}" -le "$MAX_NOTE_CHARS" ] || { echo "android-channel.sh: a note is longer than $MAX_NOTE_CHARS characters" >&2; exit 2; }
done

[ -z "$engine_apk" ] || [ -n "$plan" ] || { echo "android-channel.sh: --engine-apk needs --plan" >&2; exit 2; }

here=$(cd "$(dirname "$0")" && pwd)
base=${RELEASE_BASE_URL:-https://github.com}
issued=$(date -u +%Y-%m-%dT%H:%M:%SZ)
withdrawn_json=$(jq -cn --arg w "$withdrawn" '$w | if . == "" then [] else split(",") | map(tonumber) end')

describe_apk() {
    local file=$1 app_id=$2 asset=$3 metadata code min sum size
    metadata=$(bash "$here/android-check.sh" "$file" "$app_id") || return
    read -r code min <<< "$metadata" || return
    if command -v sha256sum >/dev/null; then
        sum=$(sha256sum "$file") || return
    else
        sum=$(shasum -a 256 "$file") || return
    fi
    size=$(wc -c < "$file" | tr -d ' ') || return
    jq -cn --argjson code "$code" --arg url "$base/$repo/releases/download/$tag/$asset" \
        --arg sha "${sum%% *}" --argjson min "$min" --argjson size "$size" \
        '{versionCode:$code, url:$url, sha256:$sha, minSdk:$min, size:$size}'
}

entries=$(describe_apk "$apk" online.agenthq.app agent-hq-android.apk)
for package in home keys engine; do
    case "$package" in
        home) file=$home_apk ;;
        keys) file=$keys_apk ;;
        engine) file=$engine_apk ;;
    esac
    [ -n "$file" ] || continue
    entry=$(describe_apk "$file" "online.agenthq.$package" "agent-hq-$package-android.apk")
    entries=$(jq -c --arg package "$package" --argjson entry "$entry" '.[$package] = $entry' <<< "$entries")
done
notes_json=$(jq -cn --arg lang "$notes_lang" '{($lang): $ARGS.positional}' --args ${notes[@]+"${notes[@]}"})

jq --arg version "$version" --argjson notes "$notes_json" --argjson seq "$seq" \
    --arg issued "$issued" --argjson rollout "$rollout" --argjson urgent "$urgent" --argjson withdrawn "$withdrawn_json" \
    '. + {version:$version, notes:$notes, seq:$seq, issued_at:$issued, rollout:$rollout, urgent:$urgent, withdrawn:$withdrawn}' \
    <<< "$entries" > "$out"

if [ -n "$plan" ]; then
    next=$(jq --slurpfile plan "$plan" '
        $plan[0] as $p
        # "version" describes the app APK, which may be an older one; "release" is this release.
        | .release = .version
        | (if $p.app.inputs then .inputs = $p.app.inputs else . end)
        | (if $p.app.version then .version = $p.app.version else . end)
        | reduce ("home", "keys", "engine") as $k (.;
            if .[$k] and $p[$k] then .[$k].inputs = $p[$k].inputs else . end)
        | if .engine then .engine.minApp = $p.engine.minApp else . end
    ' "$out")
    jq -e 'if .engine then (.engine.minApp | type == "number" and . > 0) else true end' <<< "$next" >/dev/null ||
        { echo "android-channel.sh: the plan does not say which app the engine needs" >&2; exit 1; }
    printf '%s\n' "$next" > "$out"
fi
