#!/usr/bin/env bash
# Prints a fingerprint of everything one Android package is built from, so a release can tell whether it
# changed: android-inputs.sh app|home|keys|engine [REV]
#
# Apart from the app's two extras below, each list names what is left out, never what goes in, so a new
# directory counts for every package until someone decides otherwise. A package rebuilt for nothing costs
# one needless update; a package not rebuilt when it should be leaves the phone on old code.
#
# The app also carries hq and the web app, but leaves them out here: the engine package brings those. The
# one exception is the database schema, so the hq inside the app can always open what a newer one wrote.
# That is what makes going back from an engine to the app's own copy safe.
#
# The release workflows count for the engine only. A change to how the APKs themselves are built that
# lives only in a workflow reaches the app, launcher and keyboard with their next change.
set -euo pipefail

[ $# -ge 1 ] && [ $# -le 2 ] || { echo "usage: android-inputs.sh app|home|keys|engine [REV]" >&2; exit 2; }
package=$1 rev=${2:-HEAD}

# Tests and readmes never reach an APK.
never='^apps/android/([^/]+/src/(test|androidTest)/|([^/]+/)*[^/]*\.md$)'
also='^scripts/release/android-inputs\.sh$'
case "$package" in
    app) keep='^apps/android/'
         drop='^apps/android/(home|keys|engine)/'
         also="$also|^crates/hq-db/(build\.rs\$|sql/|src/migrations)" ;;
    home) keep='^apps/android/'
          drop='^apps/android/(app|keys|engine|lexicon)/' ;;
    keys) keep='^apps/android/'
          drop='^apps/android/(app|home|engine)/' ;;
    engine) keep='.'
            drop='^(apps/android/(app|home|keys|lexicon|baselineprofile|lint-checks)/|apps/(desktop|site)/|docs/|changelog\.d/|\.github/|[^/]*\.md$)'
            also="$also|^\.github/workflows/(android|release)\.yml\$" ;;
    *) echo "android-inputs.sh: unknown package $package" >&2; exit 2 ;;
esac

list=$(git ls-tree -r --full-tree "$rev")
# Lines are "<mode> blob <object><TAB><path>"; the patterns look at the path.
selected=$(KEEP="$keep" DROP="$drop" NEVER="$never" ALSO="$also" awk -F'\t' \
    '($2 ~ ENVIRON["KEEP"] && $2 !~ ENVIRON["DROP"] && $2 !~ ENVIRON["NEVER"]) || $2 ~ ENVIRON["ALSO"]' <<< "$list")
[ -n "$selected" ] || { echo "android-inputs.sh: nothing matched for $package" >&2; exit 1; }
if command -v sha256sum >/dev/null; then
    sum=$(printf '%s\n' "$selected" | sha256sum)
else
    sum=$(printf '%s\n' "$selected" | shasum -a 256)
fi
echo "${sum%% *}"
