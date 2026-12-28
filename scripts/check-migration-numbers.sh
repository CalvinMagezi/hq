#!/bin/sh
# Finds SQL migrations this branch added whose number another branch has since taken on the base,
# and migrations already on the base that this branch edited or removed.
#
# Two branches that both pick the next number merge cleanly in git (different file names) and only
# fail the `migration_numbers_are_unique_and_in_order` test after the second one lands. This looks
# at the base branch as it is NOW, so the clash shows while the branch is still being worked on:
# in the pre-commit hook, in CI before the tests, and for whoever (a person or a helper) rebases.
#
# Usage: scripts/check-migration-numbers.sh [--fix] [--base <ref>] [--dir <path>]
#   --base  the branch to compare with (default: origin/main; fetched first when a remote exists
#           and HQ_OFFLINE is not set). No such ref: nothing to compare, exits 0 and says so.
#   --dir   the migrations folder, relative to the repo root (default crates/hq-db/sql)
#   --fix   rename each clashing file to the next free number with `git mv` (nothing else is
#           edited: a migration is found by its file name, and an unmerged one has no other
#           reference). Exits 0 when it renamed, 1 when it found a clash and `--fix` was not given.
set -eu

fix=0
base=origin/main
dir=crates/hq-db/sql
while [ $# -gt 0 ]; do
    case "$1" in
        --fix) fix=1 ;;
        --base) shift; base=${1:?--base needs a ref} ;;
        --dir) shift; dir=${1:?--dir needs a path} ;;
        *) echo "check-migration-numbers: unknown argument: $1" >&2; exit 2 ;;
    esac
    shift
done

root=$(git rev-parse --show-toplevel)
cd "$root"

# Bring the base up to date when it is a remote branch. A failure to reach the network is not a
# clash: the check then runs against what is already known, which can only miss a clash, never
# invent one.
if [ -z "${HQ_OFFLINE:-}" ]; then
    case "$base" in
        */*)
            remote=${base%%/*}
            branch=${base#*/}
            git remote get-url "$remote" >/dev/null 2>&1 &&
                git fetch --quiet --no-tags "$remote" "$branch" 2>/dev/null || true
            ;;
    esac
fi

if ! git rev-parse --verify --quiet "$base^{commit}" >/dev/null; then
    echo "check-migration-numbers: no $base to compare with; skipped."
    exit 0
fi
mb=$(git merge-base "$base" HEAD 2>/dev/null) || {
    echo "check-migration-numbers: $base and HEAD share no history; skipped."
    exit 0
}

number_of() { basename "$1" | cut -c1-3; }

# Names on the base now, and names this branch added (new files only: an edited or renamed old one
# keeps its number).
base_names=$(git ls-tree --name-only "$base" "$dir/" | sed 's|.*/||' | grep -E '^[0-9]{3}_.*\.sql$' || true)
added=$(git diff --no-renames --name-only --diff-filter=A "$mb" HEAD -- "$dir" | sed 's|.*/||' | grep -E '^[0-9]{3}_.*\.sql$' || true)

# A migration on the base has run on real databases and is never run again, so an edit to it
# reaches nobody who upgrades. A removed one is allowed only when migrations.rs lists its old
# name in RENAMED.
list=$(dirname "$dir")/src/migrations.rs
edited=0
for name in $(git diff --no-renames --name-only --diff-filter=MD "$mb" HEAD -- "$dir" | sed 's|.*/||' | grep -E '^[0-9]{3}_.*\.sql$' || true); do
    [ -f "$dir/$name" ] || ! grep -q "\"${name%.sql}\")" "$list" 2>/dev/null || continue
    echo "check-migration-numbers: $name is already on $base and was changed or removed." >&2
    echo "  Databases that ran it will not run it again. Put the change in a new file." >&2
    edited=1
done
[ "$edited" -eq 0 ] || exit 1

[ -n "$added" ] || { echo "check-migration-numbers: this branch adds no migration."; exit 0; }

highest() { # highest number among the names on stdin
    max=0
    while IFS= read -r name; do
        [ -n "$name" ] || continue
        n=$(number_of "$name" | sed 's/^0*//')
        case ${n:=0} in *[!0-9]*) continue ;; esac # not a migration, such as README.md
        [ "$n" -gt "$max" ] && max=$n
    done
    echo "$max"
}

clashes=0
next=$(( $( { printf '%s\n' "$base_names"; ls "$dir" 2>/dev/null; } | highest ) + 1 ))
for name in $added; do
    num=$(number_of "$name")
    other=$(printf '%s\n' "$base_names" | grep "^${num}_" | grep -vxF "$name" || true)
    # A second file of this branch with the same number is a clash too.
    twin=$(printf '%s\n' "$added" | grep "^${num}_" | grep -vxF "$name" | head -1 || true)
    if [ -z "$other" ] && { [ -z "$twin" ] || [ "$name" \< "$twin" ]; }; then
        continue
    fi
    clashes=$((clashes + 1))
    new=$(printf '%03d' "$next")_${name#???_}
    taken_by=${other:-$twin}
    if [ "$fix" -eq 1 ]; then
        git mv "$dir/$name" "$dir/$new"
        echo "check-migration-numbers: renamed $name to $new ($taken_by has $num on $base)."
        next=$((next + 1))
    else
        echo "check-migration-numbers: $name has number $num, which $taken_by already has on $base." >&2
        echo "  Fix: scripts/check-migration-numbers.sh --fix   (renames it to $new)" >&2
    fi
done

if [ "$clashes" -gt 0 ] && [ "$fix" -eq 0 ]; then
    echo "  If a build people run already used the old name, also add it to RENAMED in crates/hq-db/src/migrations.rs." >&2
    exit 1
fi
[ "$clashes" -gt 0 ] || echo "check-migration-numbers: $(printf '%s\n' "$added" | wc -l | tr -d ' ') new migration(s), numbers free on $base."
