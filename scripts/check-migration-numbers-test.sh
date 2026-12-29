#!/bin/sh
# Tests check-migration-numbers.sh in a throwaway repository. No network.
# Run: sh scripts/check-migration-numbers-test.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
fails=0
fail() { echo "FAIL: $*" >&2; fails=$((fails + 1)); }

export HQ_OFFLINE=1
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com
cd "$t"
git init -q -b main .
mkdir -p crates/hq-db/sql
: > crates/hq-db/sql/001_a.sql
: > crates/hq-db/sql/002_b.sql
git add . && git commit -qm base
git branch work
# main moves on: takes 003 and 004.
: > crates/hq-db/sql/003_main_one.sql
: > crates/hq-db/sql/004_main_two.sql
git add . && git commit -qm "main moves"
git checkout -q work
: > crates/hq-db/sql/003_mine.sql
: > crates/hq-db/sql/004_mine_too.sql
git add . && git commit -qm "my migrations"

run() { sh "$here/check-migration-numbers.sh" --base main "$@"; }

# 1. Both clash: the check fails and names both.
if out=$(run 2>&1); then fail "clash not found: $out"; fi
case "$out" in *003_mine.sql*004_mine_too.sql*) ;; *) fail "output should name both files: $out" ;; esac

# 2. --fix renames them to 005 and 006, in order, and then the check is clean.
run --fix >/dev/null 2>&1 || fail "--fix failed"
[ -f crates/hq-db/sql/005_mine.sql ] || fail "003_mine.sql should be 005_mine.sql: $(ls crates/hq-db/sql)"
[ -f crates/hq-db/sql/006_mine_too.sql ] || fail "004_mine_too.sql should be 006_mine_too.sql"
git add -A && git commit -qm fixed
run >/dev/null 2>&1 || fail "still clashing after --fix"

# 3. A branch with a free number passes, and one with no migration says so.
git checkout -q -b clean main
: > crates/hq-db/sql/005_free.sql
git add . && git commit -qm free
run >/dev/null 2>&1 || fail "a free number was refused"
git checkout -q -b none main
run 2>&1 | grep -q "adds no migration" || fail "no-migration branch should say so"

# 4. Two files of one branch with the same number: one is renumbered.
git checkout -q -b twins main
: > crates/hq-db/sql/005_x.sql
: > crates/hq-db/sql/005_y.sql
git add . && git commit -qm twins
if run >/dev/null 2>&1; then fail "twin numbers not found"; fi
run --fix >/dev/null 2>&1 || fail "--fix on twins failed"
[ "$(ls crates/hq-db/sql | grep -c '^005_')" = 1 ] || fail "twins still share a number: $(ls crates/hq-db/sql)"

# 5. A base that does not exist is skipped, not failed.
sh "$here/check-migration-numbers.sh" --base nowhere >/dev/null 2>&1 || fail "missing base should pass"

# 6. A migration already on the base may not be edited or removed.
git checkout -q -b edited main
echo 'CREATE TABLE late (x);' >> crates/hq-db/sql/001_a.sql
git commit -qam edit
if out=$(run 2>&1); then fail "an edited migration passed: $out"; fi
git checkout -q -b removed main
git rm -q crates/hq-db/sql/002_b.sql
git commit -qm remove
if run >/dev/null 2>&1; then fail "a removed migration passed"; fi

# 7. A renumber that migrations.rs records in RENAMED passes.
mkdir -p crates/hq-db/src
echo '    ("005_b", "002_b"),' > crates/hq-db/src/migrations.rs
: > crates/hq-db/sql/005_b.sql
git add -A && git commit -qm renamed
run >/dev/null 2>&1 || fail "a recorded rename was refused"

[ "$fails" -eq 0 ] && echo "check-migration-numbers-test: ok"
exit "$fails"
