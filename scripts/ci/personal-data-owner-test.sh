#!/usr/bin/env bash
# Tests the owner-name check in scripts/personal-data-scan.sh against throwaway repositories, then
# against this repository. No network. The names below are made up.
# Run: bash scripts/ci/personal-data-owner-test.sh
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
# Not the list of whoever runs this.
export AGENT_HQ_TASK_WORDS="$t/no-task-words"
fails=0

new_repo() {
    root=$(mktemp -d -p "$t")
    mkdir -p "$root/scripts"
    cp "$repo/scripts/personal-data-scan.sh" "$repo/scripts/personal-data-baseline.txt" \
        "$repo/scripts/secret-shapes.txt" "$repo/scripts/photo-metadata.py" "$repo/scripts/task-words.py" "$root/scripts/"
    git -C "$root" init -q
    printf 'MIT License\n\nCopyright (c) 2026 Ana Quill\n' > "$root/LICENSE"
}
scan() { (cd "$root" && git add -A && bash scripts/personal-data-scan.sh "$@") > "$t/out" 2>&1; }
ok() { if "$@"; then :; else echo "FAIL (should pass): $*" >&2; cat "$t/out" >&2; fails=$((fails + 1)); fi; }
no() { if "$@"; then echo "FAIL (should refuse): $*" >&2; fails=$((fails + 1)); fi; }
says() { grep -qF -- "$1" "$t/out" || { echo "FAIL: output lacks '$1'" >&2; cat "$t/out" >&2; fails=$((fails + 1)); }; }
quiet() { if grep -qF -- "$1" "$t/out"; then echo "FAIL: output repeats '$1'" >&2; fails=$((fails + 1)); fi; }
put() { printf '%s\n' "$2" > "$root/$1"; }

# 1. The owner's first name in prose fails, in any letter case, and the output names the file and
#    line, never the name.
new_repo
put docs.md "Ana decides, in the owner's own words."
no scan; says "personal data in docs.md (lines 1)"; quiet "Ana"
new_repo
put docs.md "an ANA note"
no scan; says "personal data in docs.md"

# 2. So does the last name, and a slug made from the name.
new_repo
put code.rs 'let x = "quill-s-macbook";'
no scan; says "personal data in code.rs"
new_repo
put code.rs 'name = "ana-s-laptop"'
no scan; says "personal data in code.rs"

# 3. Repository coordinates and handles are not the name standing alone.
new_repo
put README.md 'git clone https://github.com/AnaQuill/hq.git, docker pull ghcr.io/anaquill/hq, brew install AnaQuill/tap/hq'
put .github-owners '/scripts/ @AnaQuill'
ok scan; says "clean"

# 4. The copyright line, the NOTICE line and a package publisher credit the holder and pass.
new_repo
put NOTICE 'Copyright (c) 2026 Ana Quill, MIT License (see LICENSE).'
put pkg.yaml 'Publisher: Ana Quill'
ok scan

# 5. The same name anywhere else in those files does not.
new_repo
put NOTICE 'Thanks to Ana Quill for the idea.'
no scan; says "personal data in NOTICE"

# 6. No LICENSE, no owner check: only the baseline runs, so a fork without one still scans.
new_repo
rm "$root/LICENSE"
put docs.md "Ana decides."
ok scan

# 7. A year range and several words: every word of the holder counts.
new_repo
printf 'Copyright (c) 2024-2026 Ana B. Quill\n' > "$root/LICENSE"
put docs.md "Quill wrote this."
no scan; says "personal data in docs.md"

# 8. The history mode keeps what was written then: the owner check is for the tree.
new_repo
put docs.md "Ana decides."
(cd "$root" && git add -A && git -c user.name=t -c user.email=t@example.com commit -q -m one)
ok scan --history; says "history clean"

# 9. The pass that picks which files to read misses none that the reading would refuse: a zero byte
#    inside the word, far into the file too, a harmless match inside it, a name with a space or an
#    accent, a file deleted but still listed.
new_repo
printf 'An\0a decides.\n' > "$root/zero.bin"
{ printf 'a%.0s' {1..90000}; printf '\nQui\0ll\n'; } > "$root/late.txt"
put joined.txt 'An/Users/<x>a decides.'
put 'a b.txt' 'Ana'
put 'é.txt' 'Ana'
put gone.txt 'Ana'
put fine.txt 'Nothing here.'
(cd "$root" && git add -A && rm gone.txt && { bash scripts/personal-data-scan.sh || true; }) > "$t/out" 2>&1
for f in zero.bin late.txt joined.txt 'a b.txt' 'é.txt'; do says "personal data in $f"; done
says "5 file(s) match"

# 10. This repository passes.
root="$repo"
(cd "$repo" && bash scripts/personal-data-scan.sh) > "$t/out" 2>&1 || { echo "FAIL: this repository does not pass" >&2; cat "$t/out" >&2; fails=$((fails + 1)); }

if [ "$fails" -gt 0 ]; then echo "personal-data-owner-test: $fails failure(s)" >&2; exit 1; fi
echo "personal-data-owner-test: ok"
