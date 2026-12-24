#!/usr/bin/env bash
# Fails when a tracked file (or, with --history, any line ever added) matches a
# personal-data pattern.
#
#   personal-data-scan.sh [--history] [EXTRA_DENYLIST_FILE]
#
# Patterns: the in-repo baseline (scripts/personal-data-baseline.txt), plus an
# optional extra denylist (extended regexes, one per line) from the file
# argument or $AGENT_HQ_DENYLIST, plus the PERSONAL_DENYLIST environment
# variable. The extra lists live outside the repo so they never ship. Paths in
# .personal-data-allow (one per line) are skipped in the working-tree scan.
#
# The working-tree scan also treats the copyright holder named in LICENSE as private: each word of
# the name (three letters or more, any letter case) is a finding anywhere except in the copyright
# and "Publisher:" lines that credit the holder. The name is read from LICENSE, so it is never typed
# into this repository's scan files and a fork guards its own owner. Repository coordinates such as
# `owner/repo`, `ghcr.io/owner/...` and `@owner` stay fine: a word only counts when it stands alone.
# Output names files and line numbers only, never the matched text. Any tool
# error (grep status 2 or above, sed or git failure) fails the scan.
set -euo pipefail
export LC_ALL=C

BASELINE="${PERSONAL_BASELINE:-scripts/personal-data-baseline.txt}"
ALLOW=".personal-data-allow"
history=0
if [ "${1:-}" = "--history" ]; then history=1; shift; fi
EXTRA_FILE="${1:-${AGENT_HQ_DENYLIST:-}}"

die() { echo "personal-data-scan: $*" >&2; exit 2; }
[ -s "$BASELINE" ] || die "baseline $BASELINE missing"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
deny="$work/deny"

# Patterns only: skip comments, blanks and the "!" benign lines.
patterns() { grep -vE '^(#|!|[[:space:]]*$)' "$1" || [ $? -eq 1 ]; }
{
    patterns "$BASELINE"
    if [ -n "$EXTRA_FILE" ] && [ -s "$EXTRA_FILE" ]; then patterns "$EXTRA_FILE"; fi
    if [ -n "${PERSONAL_DENYLIST:-}" ]; then printf '%s\n' "$PERSONAL_DENYLIST" | patterns /dev/stdin; fi
} > "$deny"
[ -s "$deny" ] || die "no patterns loaded"

benign_re=$({ grep -E '^!' "$BASELINE" || [ $? -eq 1 ]; } | sed 's/^!//' | paste -sd'|' -)
[ -n "$benign_re" ] || benign_re='^$'

# The copyright holder's own name (working tree only: history keeps what was written then).
ci_word() {
    local w=$1 out="" c i
    for ((i = 0; i < ${#w}; i++)); do
        c=${w:i:1}
        case $c in [A-Za-z]) out+="[${c^^}${c,,}]" ;; *) out+=$c ;; esac
    done
    printf '%s' "$out"
}
holder=""
if [ "$history" -eq 0 ] && [ -f LICENSE ]; then
    holder=$(sed -nE 's/^Copyright \(c\) [0-9]{4}(-[0-9]{4})?[[:space:]]+//p' LICENSE | head -1 | sed -E 's/[,;].*$//; s/[[:space:]]+$//; s/\.$//')
fi
if [ -n "$holder" ]; then
    for w in $holder; do
        w=${w//[^A-Za-z]/}
        [ "${#w}" -ge 3 ] || continue
        printf '\\b%s\\b\n' "$(ci_word "$w")" >> "$deny"
    done
    holder_re=$(printf '%s' "$holder" | sed -E 's/[][\\.*^$(){}?+|\/]/\\&/g')
    benign_re="$benign_re|Copyright \\(c\\) [0-9]{4}(-[0-9]{4})?[[:space:]]+$holder_re|Publisher:[[:space:]]+$holder_re"
fi
# A control character as the sed delimiter, so patterns may contain any printable character.
d=$'\001'
strip_benign() { sed -E "s${d}(${benign_re})${d}${d}g"; }

if [ "$history" -eq 1 ]; then
    # Added lines only, attributed to the commit and file they were added in.
    hits=$(git log --all --no-merges -p --no-color --format='@@commit %h' -U0 | strip_benign |
        awk -v denyfile="$deny" '
            BEGIN { while ((getline l < denyfile) > 0) pats[++n] = l }
            /^@@commit / { commit = $2; next }
            /^\+\+\+ b\// { file = substr($0, 7); next }
            /^\+[^+]/ || /^\+$/ {
                for (i = 1; i <= n; i++) if ($0 ~ pats[i]) { seen[file " (commit " commit ")"] = 1; break }
            }
            END { for (k in seen) print k }' | sort)
    if [ -n "$hits" ]; then
        printf 'personal data added in history:\n%s\n' "$hits"
        echo "personal-data-scan: history matches" >&2
        exit 1
    fi
    echo "personal-data-scan: history clean"
    exit 0
fi

# Reading every file on its own takes over a minute and a half, and nearly all of them hold nothing
# to look at. One pass first picks the files with a denied or a benign match, and the binary ones
# (the loop drops zero bytes, which can join two halves of a word). Any other file is the same
# before and after the benign text is taken out, so "no match here" is the loop's own answer.
{ cat "$deny"; printf '%s\n' "$benign_re"; } > "$work/look"
tracked() { git ls-files "$@" -z -- . ':!Cargo.lock' ':!*.lock' ':!*.png' ':!*.jpg' ':!*.ico'; }
candidates() {
    tracked > "$work/files" || return 2
    # A deleted file is still listed, so what is not there is left out before grep sees it.
    while IFS= read -r -d '' f; do
        if [ -f "$f" ]; then printf '%s\0' "$f"; fi
    done < "$work/files" > "$work/present"
    # No match is an answer (1); anything above it is an error, which 255 makes xargs report.
    LOOK="$work/look" xargs -0 -n 200 sh -c \
        'grep -laEf "$LOOK" -- /dev/null "$@"; [ $? -le 1 ] || exit 255' scan < "$work/present" > "$work/found" || return 2
    # git reads each file whole to say what its line ends are; a binary one is "w/-text".
    tracked --eol > "$work/eol" || return 2
    while IFS= read -r -d '' f; do
        case $f in *w/-text*) printf '%s\n' "${f#*$'\t'}" ;; esac
    done < "$work/eol" >> "$work/found"
    sort -u "$work/found"
}
candidates > "$work/candidates" || die "could not list the files to read"

hits=0
while IFS= read -r file; do
    if [ -f "$ALLOW" ] && grep -qxF -- "$file" "$ALLOW"; then continue; fi
    [ -f "$file" ] || continue
    cleaned=$(strip_benign < "$file" | tr -d '\000')
    rc=0
    lines=$(printf '%s\n' "$cleaned" | grep -nIEf "$deny" | cut -d: -f1 | paste -sd, -) || rc=$?
    # With pipefail the pipeline status is grep's: 0 = matches, 1 = none, 2+ = error.
    case "$rc" in
        0) echo "personal data in $file (lines $lines)"; hits=$((hits + 1)) ;;
        1) ;;
        *) die "grep failed on $file (status $rc)" ;;
    esac
done < "$work/candidates"

if [ "$hits" -gt 0 ]; then
    echo "personal-data-scan: $hits file(s) match" >&2
    exit 1
fi
echo "personal-data-scan: clean"
