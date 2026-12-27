#!/usr/bin/env bash
# Fails when something that is about to be published matches a personal-data pattern.
#
#   personal-data-scan.sh [EXTRA_DENYLIST_FILE]                 every tracked file (CI)
#   personal-data-scan.sh --staged [EXTRA_DENYLIST_FILE]        what the next commit adds
#   personal-data-scan.sh --message FILE [EXTRA_DENYLIST_FILE]  a commit message being written
#   personal-data-scan.sh --text FILE [EXTRA_DENYLIST_FILE]     any other text (a branch name, a pull request)
#   personal-data-scan.sh --commits "REVS" [EXTRA_DENYLIST_FILE]  every commit in a range, before a push
#   personal-data-scan.sh --history [EXTRA_DENYLIST_FILE]       every commit there is
#
# --commits and --history read each commit on its own: its message, who it says wrote it, its file
# names and each line it added, so a line one commit adds and the next takes away is still found.
# GitHub keeps every commit that was ever pushed, a force-pushed one too, so what counts is the
# commit and not the final diff.
#
# Patterns: the in-repo baseline (scripts/personal-data-baseline.txt), plus an
# optional extra denylist (extended regexes, one per line) from the file
# argument, $AGENT_HQ_DENYLIST or ~/.config/agent-hq/denylist, plus the PERSONAL_DENYLIST
# environment variable. The extra lists live outside the repo so they never ship. Paths in
# .personal-data-allow (one per line) are skipped in the working-tree scan and for the file types.
# New content (every mode but the working tree) is also held to scripts/secret-shapes.txt, and the
# denylist then ignores letter case. A made-up key in a test says `gitleaks:allow` on its line.
# New content is also held to the wording of your own HQ tasks, where you keep that list
# (scripts/task-words.py says how).
# KEY_SHAPES=0 leaves the key shapes out, where gitleaks reads the same commits (CI).
#
# The working-tree scan also treats the copyright holder named in LICENSE as private: each word of
# the name (three letters or more, any letter case) is a finding anywhere except in the copyright
# and "Publisher:" lines that credit the holder. The name is read from LICENSE, so it is never typed
# into this repository's scan files and a fork guards its own owner. Repository coordinates such as
# `owner/repo`, `ghcr.io/owner/...` and `@owner` stay fine: a word only counts when it stands alone.
# Output names files, commits and line numbers only, never the matched text. Any tool
# error (grep status 2 or above, sed or git failure) fails the scan.
set -euo pipefail
export LC_ALL=C

HERE=$(cd "$(dirname "$0")" && pwd)
BASELINE="${PERSONAL_BASELINE:-scripts/personal-data-baseline.txt}"
SHAPES="$HERE/secret-shapes.txt"
ALLOW=".personal-data-allow"
export AGENT_HQ_TASK_WORDS="${AGENT_HQ_TASK_WORDS:-${HOME:-}/.config/agent-hq/task-words}"
TASK_WORDS="$AGENT_HQ_TASK_WORDS"
# Files that hold keys, databases, logs or a phone's photos. The text scan cannot read most of them.
BLOCKED='\.(heic|heif|db|sqlite3?|log|pem|key|p12|pfx|jks|keystore|mobileprovision|har|pcapng|pcap|hprof|pyc|vcf|mbox)(-wal|-shm|-journal)?$|(^|/)(\.env(\..*)?|denylist|id_(rsa|dsa|ecdsa|ed25519)|\.netrc|\.ds_store)$'
BLOCKED_OK='(^|/)\.env\.(example|sample|template)$'
# Addresses a commit may carry. Anything else in the author or committer field is a real mailbox.
PUBLIC_ID='^([^@]+@users\.noreply\.github\.com|noreply@(github|anthropic)\.com|[^@]+@example\.(com|org|net))$'

mode=tree
arg=""
case "${1:-}" in
    --history) mode=history; shift ;;
    --staged) mode=staged; shift ;;
    --commits) mode=commits; arg="${2:?--commits needs revisions}"; shift 2 ;;
    --message | --text) mode=${1#--}; arg="${2:?$1 needs a file}"; shift 2 ;;
    --*) echo "personal-data-scan: unknown option $1" >&2; exit 2 ;;
esac
EXTRA_FILE="${1:-${AGENT_HQ_DENYLIST:-${HOME:-}/.config/agent-hq/denylist}}"

die() { echo "personal-data-scan: $*" >&2; exit 2; }
[ -s "$BASELINE" ] || die "baseline $BASELINE missing"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Patterns only: skip comments, blanks and the "!" and "%" benign lines.
patterns() { tr -d '\r' < "$1" | { grep -vE '^(#|!|%|[[:space:]]*$)' || [ $? -eq 1 ]; }; }
patterns "$BASELINE" > "$work/base"
{
    if [ -n "$EXTRA_FILE" ] && [ -s "$EXTRA_FILE" ]; then patterns "$EXTRA_FILE"; fi
    if [ -n "${PERSONAL_DENYLIST:-}" ]; then printf '%s\n' "$PERSONAL_DENYLIST" | patterns /dev/stdin; fi
} > "$work/extra"
[ -s "$work/base" ] || die "no patterns loaded"
cat "$work/base" "$work/extra" > "$work/deny"
deny="$work/deny"

benign() { { grep -E "^$1" "$BASELINE" || [ $? -eq 1 ]; } | sed "s/^$1//" | paste -sd'|' -; }
benign_re=$(benign '!')
[ -n "$benign_re" ] || benign_re='^$'
# "%" lines are benign only where a mailbox name starts: `me@` is a placeholder, `jo.me@` is not.
bounded_re=$(benign '%')
[ -n "$bounded_re" ] || bounded_re='^$'

# The copyright holder's own name (files only: a commit credits its author by name).
ci_word() {
    printf '%s\n' "$1" | awk '{ for (i = 1; i <= length($0); i++) { c = substr($0, i, 1); printf "[%s%s]", toupper(c), tolower(c) } }'
}
holder=""
if { [ "$mode" = tree ] || [ "$mode" = staged ]; } && [ -f LICENSE ]; then
    holder=$(sed -nE 's/^Copyright \(c\) [0-9]{4}(-[0-9]{4})?[[:space:]]+//p' LICENSE | head -1 | sed -E 's/[,;].*$//; s/[[:space:]]+$//; s/\.$//')
fi
if [ -n "$holder" ]; then
    for w in $holder; do
        w=${w//[^A-Za-z]/}
        [ "${#w}" -ge 3 ] || continue
        printf '\\b%s\\b\n' "$(ci_word "$w")" | tee -a "$work/base" >> "$deny"
    done
    holder_re=$(printf '%s' "$holder" | sed -E 's/[][\\.*^$(){}?+|\/]/\\&/g')
    benign_re="$benign_re|Copyright \\(c\\) [0-9]{4}(-[0-9]{4})?[[:space:]]+$holder_re|Publisher:[[:space:]]+$holder_re"
fi
# A control character as the sed delimiter, so patterns may contain any printable character.
d=$'\001'
strip_benign() {
    sed -E -e "s${d}(^|[^A-Za-z0-9._%+'-])(${bounded_re})${d}\\1${d}g" -e "s${d}(${benign_re})${d}${d}g"
}

# The numbers of the lines in file $1 that new content may not hold.
new_lines() {
    local rc list flags
    strip_benign < "$1" > "$work/stripped"
    if [ "${KEY_SHAPES:-1}" = 1 ]; then patterns "$SHAPES"; fi > "$work/shapes"
    # A line that says it is a made-up key is only excused from the key shapes.
    sed '/gitleaks:allow/s/.*//' "$1" > "$work/unexcused"
    : > "$work/numbers"
    for list in base extra shapes; do
        flags=-naE
        [ "$list" != extra ] || flags=-naiE
        rc=0
        if [ "$list" = shapes ]; then
            grep "$flags" -f "$work/$list" "$work/unexcused" > "$work/one" || rc=$?
        else
            grep "$flags" -f "$work/$list" "$work/stripped" > "$work/one" || rc=$?
        fi
        [ "$rc" -le 1 ] || die "grep failed (status $rc)"
        cut -d: -f1 "$work/one" >> "$work/numbers"
    done
    if [ -e "$TASK_WORDS" ]; then
        python3 -I "$HERE/task-words.py" match < "$1" >> "$work/numbers" || die "the list of task wording could not be used"
    fi
    sort -n -u "$work/numbers"
}
refused_type() {
    printf '%s\n' "$1" | grep -qiE "$BLOCKED" || return 1
    if printf '%s\n' "$1" | grep -qiE "$BLOCKED_OK"; then return 1; fi
    if [ -f "$ALLOW" ] && grep -qxF -- "$1" "$ALLOW"; then return 1; fi
}
# Reads "git --raw -z" records on stdin and prints "blob<TAB>path" for each file added or changed.
raw_blobs() {
    local meta path to sha
    while IFS= read -r -d '' meta; do
        meta="${meta#$'\n'}"
        case $meta in :*) ;; *) continue ;; esac
        IFS= read -r -d '' path || return 0
        read -r _ to _ sha _ <<< "$meta"
        case $to in 000000 | 160000) continue ;; esac
        printf '%s\t%s\n' "$sha" "$path"
    done
}
# What stands in the way of the files listed as "blob<TAB>path" in $1: their type, or a place or
# an owner written inside a photo.
refused_files() {
    local sha path
    while IFS=$'\t' read -r sha path; do
        if refused_type "$path"; then echo "file type not allowed: $path"; continue; fi
        case $path in
            *.[jJ][pP][gG] | *.[jJ][pP][eE][gG] | *.[pP][nN][gG] | *.[wW][eE][bB][pP] | *.[tT][iI][fF]* | *.[mM][pP]4 | *.[mM][oO][vV])
                command -v python3 > /dev/null || continue
                git cat-file blob "$sha" > "$work/picture"
                if ! python3 -I "$HERE/photo-metadata.py" "$work/picture"; then
                    echo "photo says where, by whom or on what it was taken: $path"
                fi ;;
        esac
    done < "$1"
}

if [ "$mode" = message ] || [ "$mode" = text ]; then
    if [ "$mode" = message ]; then
        # Without git's own comment lines and the diff of a verbose commit.
        sed -e '/^# -* >8 -*$/,$d' -e '/^#/d' "$arg" > "$work/input"
    else
        cat -- "$arg" > "$work/input"
    fi
    numbers=$(new_lines "$work/input")
    if [ -n "$numbers" ]; then
        echo "personal data in the $mode (lines $(printf '%s\n' "$numbers" | paste -sd, -))"
        echo "personal-data-scan: the $mode matches" >&2
        exit 1
    fi
    echo "personal-data-scan: $mode clean"
    exit 0
fi

if [ "$mode" = commits ] || [ "$mode" = history ] || [ "$mode" = staged ]; then
    show=(-p -c -U0 --text --no-renames --no-textconv --no-ext-diff --no-color --src-prefix=a/ --dst-prefix=b/)
    : > "$work/hits"
    if [ "$mode" = staged ]; then
        gitlog() { echo '@@commit staged'; git -c core.quotepath=off diff --cached "$@"; }
        rawlog() { git diff --cached --raw --no-abbrev -z --no-renames --diff-filter=AMT; }
    else
        # Split on purpose: it holds several git revision arguments.
        [ "$mode" = commits ] || arg=--all
        read -r -a revs <<< "$arg"
        gitlog() { git -c core.quotepath=off log "${revs[@]}" "$@" --format='@@commit %h%n%w(0,1,1)%an <%ae>%n%cn <%ce>%n%B'; }
        rawlog() { git log "${revs[@]}" --no-merges --raw --no-abbrev -z --no-renames --diff-filter=AMT --format=; }
    fi
    rawlog > "$work/raw"
    raw_blobs < "$work/raw" | sort -u > "$work/blobs"
    # One line of text per line of labels. A commit's own text is indented by one space, so a
    # "diff" in the first column can only be git's. In a merge, a line that is new against every
    # parent carries one plus for each of them.
    gitlog "${show[@]}" | tr '\000' ' ' | awk -v labels="$work/labels" '
        function out(text, label) { print text; print label > labels }
        /^@@commit / { commit = $2; where = "meta"; next }
        /^diff --/ { where = "header"; next }
        where == "meta" { out(substr($0, 2), "the message or author of commit " commit); next }
        /^@@+ / { match($0, /^@+/); parents = RLENGTH - 1; where = "body"; next }
        where == "header" { if (/^\+\+\+ /) { file = substr($0, 7); sub(/\t$/, "", file) } next }
        where == "body" {
            plus = 1
            for (i = 1; i <= parents; i++) if (substr($0, i, 1) != "+") plus = 0
            if (plus) out(substr($0, parents + 1), file (commit == "staged" ? "" : " (commit " commit ")"))
        }' > "$work/added"
    # A folder called home is not somebody's home, so a path is read as words.
    cut -f2- "$work/blobs" | tr / ' ' >> "$work/added"
    sed 's/.*/a file name/' "$work/blobs" >> "$work/labels"
    new_lines "$work/added" > "$work/found"
    awk 'NR == FNR { want[$1] = 1; next } FNR in want { print "personal data in " $0 }' "$work/found" "$work/labels" >> "$work/hits"
    refused_files "$work/blobs" >> "$work/hits"
    if [ "$mode" = commits ] && [ "${HQ_ALLOW_PUBLIC_EMAIL:-0}" != 1 ]; then
        # `noreply@users.noreply.github.com` looks private and is not: GitHub credits it to the
        # stranger whose account is called "noreply".
        git log "${revs[@]}" --format='%h %ae%n%h %ce' | while read -r commit email; do
            if [ "$email" = noreply@users.noreply.github.com ] || ! [[ "$email" =~ $PUBLIC_ID ]]; then
                echo "author or committer address of commit $commit is not a GitHub no-reply address"
            fi
        done >> "$work/hits"
    fi
    if [ -s "$work/hits" ]; then
        sort -u "$work/hits"
        echo "personal-data-scan: $mode matches" >&2
        exit 1
    fi
    echo "personal-data-scan: $mode clean"
    exit 0
fi

# Reading every file on its own takes over a minute and a half, and nearly all of them hold nothing
# to look at. One pass first picks the files with a denied or a benign match, and the binary ones
# (the loop drops zero bytes, which can join two halves of a word). Any other file is the same
# before and after the benign text is taken out, so "no match here" is the loop's own answer.
{ cat "$deny"; printf '%s\n' "$benign_re" "$bounded_re"; } > "$work/look"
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

git -c core.quotepath=off ls-files > "$work/names"
# (A compiled Python file is only refused when it is new: branches older than this check carry two.)
{ grep -iE "$BLOCKED" "$work/names" || [ $? -eq 1 ]; } | sed '/\.pyc$/d' > "$work/typed"
while IFS= read -r file; do
    if refused_type "$file"; then echo "file type not allowed: $file"; hits=$((hits + 1)); fi
done < "$work/typed"
# The private list ignores letter case in new content. What the tree already holds in another
# letter case is counted and not failed.
if [ -s "$work/extra" ]; then
    holding() {
        LOOK="$work/extra" HOW="$1" xargs -0 -n 200 sh -c \
            'grep "$HOW" -f "$LOOK" -- /dev/null "$@"; [ $? -le 1 ] || exit 255' scan < "$work/present" | wc -l
    }
    other=$(($(holding -lIiE) - $(holding -lIE)))
    [ "$other" -eq 0 ] || echo "personal-data-scan: note: $other tracked file(s) hold a private word in another letter case"
fi

if [ "$hits" -gt 0 ]; then
    echo "personal-data-scan: $hits file(s) match" >&2
    exit 1
fi
echo "personal-data-scan: clean"
