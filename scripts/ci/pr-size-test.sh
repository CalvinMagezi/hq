#!/usr/bin/env bash
# Tests pr-size.py against a throwaway git repository. No network.
# Run: bash scripts/ci/pr-size-test.sh
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
fails=0
says() { grep -qF -- "$1" "$t/out" || { echo "FAIL: output lacks '$1'" >&2; cat "$t/out" >&2; fails=$((fails + 1)); }; }
lacks() { if grep -qF -- "$1" "$t/out"; then echo "FAIL: output has '$1'" >&2; cat "$t/out" >&2; fails=$((fails + 1)); fi; }
lines() { awk -v n="$1" 'BEGIN{for(i=1;i<=n;i++) printf "fn f%d() {}\n", i}'; }
run() { python3 -I "$here/pr-size.py" --root "$t/repo" --base main --head work > "$t/out" 2>&1; }

mkdir -p "$t/repo/crates/demo/src" "$t/repo/crates/demo/tests" "$t/repo/docs"
git -C "$t/repo" init -q -b main
git -C "$t/repo" config user.email t@example.com
git -C "$t/repo" config user.name t
lines 100 > "$t/repo/crates/demo/src/lib.rs"
git -C "$t/repo" add -A && git -C "$t/repo" commit -qm base
git -C "$t/repo" checkout -qb work

# 1. Growth in production code, a test and a doc are told apart.
lines 30 >> "$t/repo/crates/demo/src/lib.rs"
lines 50 > "$t/repo/crates/demo/tests/guard.rs"
echo "notes" > "$t/repo/docs/NOTES.md"
git -C "$t/repo" add -A && git -C "$t/repo" commit -qm grow
run
says "| Production code | 30 | 0 | +30 |"
says "| Tests | 50 | 0 | +50 |"
says "| Docs and changelog | 1 | 0 | +1 |"
says "Production code grew by 30 lines"
says '`crates/demo`: +30 -0 (+30)'

# 2. Removing production code reads as a shrink.
lines 10 > "$t/repo/crates/demo/src/lib.rs"
git -C "$t/repo" add -A && git -C "$t/repo" commit -qm shrink
run
says "Production code did not grow"
lacks "grew by"

# 3. A bad ref does not fail the job: it is a report, not a gate.
python3 -I "$here/pr-size.py" --root "$t/repo" --base nope --head work > "$t/out" 2>&1 || { echo "FAIL: exited non-zero" >&2; fails=$((fails + 1)); }

[ "$fails" -eq 0 ] && echo "pr-size tests passed"
exit "$fails"
