#!/usr/bin/env bash
# Writes a main release's notes from what it actually carries, so a missing piece is never silent.
#   release-notes.sh --tag TAG --sha SHA --run-url URL [--without-mac]
# Needs GH_REPO and a `gh` that can edit releases. --without-mac is for the Release run, whose Mac
# builds follow it. Prints the missing pieces, and writes `complete=true|false` to $GITHUB_OUTPUT.
set -euo pipefail

tag="" sha="" run_url="" without_mac=0
die() { echo "release-notes.sh: $*" >&2; exit 1; }
while [ $# -gt 0 ]; do
    if [ "$1" = --without-mac ]; then without_mac=1; shift; continue; fi
    [ $# -ge 2 ] || die "missing value for $1"
    case "$1" in
        --tag) tag=$2 ;;
        --sha) sha=$2 ;;
        --run-url) run_url=$2 ;;
        *) die "unknown argument $1" ;;
    esac
    shift 2
done
[ -n "$tag" ] && [ -n "$sha" ] && [ -n "$run_url" ] || die "usage: release-notes.sh --tag TAG --sha SHA --run-url URL [--without-mac]"
here=$(cd "$(dirname "$0")" && pwd)

args=(--version "${tag#v}")
[ "$without_mac" -eq 0 ] || args+=(--without-mac)
# GitHub answers with a 500 now and then: try again before giving up.
retry() {
    local n
    for n in 1 2 3; do
        "$@" && return 0
        sleep $((n * ${RETRY_SECS:-5}))
    done
    "$@"
}

assets=$(retry gh release view "$tag" --json assets --jq '.assets[].name')
missing=$(bash "$here/completeness.sh" "${args[@]}" <<< "$assets")

notes="Build of ${sha} from main. Promote with the Promote workflow."
[ "$without_mac" -eq 0 ] || notes+=$'\n\n'"The Mac builds are added after this, by the Mac release run."
complete=true
if [ -n "$missing" ]; then
    complete=false
    list="- ${missing//$'\n'/$'\n'- }"
    notes+=$'\n\n'"**Not in this build:**"$'\n'"$list"$'\n\n'"These did not build or publish in [this run]($run_url), or a newer release overtook them. Devices that need them stay on the last build that had them."
    printf '%s is missing:\n%s\n' "$tag" "$list"
    echo "::warning title=Incomplete release::$tag is missing: $(paste -sd, <<< "$missing")"
else
    echo "$tag carries everything this run is responsible for."
fi
[ -z "${GITHUB_OUTPUT:-}" ] || echo "complete=$complete" >> "$GITHUB_OUTPUT"
# The Mac builds are started after this script, so notes that cannot be written must not stop them.
retry gh release edit "$tag" --notes "$notes" || echo "::warning::could not write the notes of $tag"
