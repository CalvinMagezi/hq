#!/usr/bin/env bash
# Tests what scripts/personal-data-scan.sh says about commits, messages, pull request text, file
# types and photos, and the git hooks that run it before anything leaves the machine. Throwaway
# repositories, no network. Every name, address and key below is made up, and the ones that have
# the shape of a real key are put together at run time.
# Run: bash scripts/ci/personal-data-commits-test.sh
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
export HOME="$t/home" GIT_CONFIG_NOSYSTEM=1 HQ_SKIP_FMT=1
unset AGENT_HQ_TASK_WORDS PERSONAL_DENYLIST AGENT_HQ_DENYLIST PERSONAL_BASELINE HQ_ALLOW_PUBLIC_EMAIL
mkdir -p "$HOME/.config/agent-hq"
printf '# people and companies\nzorblatt\n' > "$HOME/.config/agent-hq/denylist"
fails=0

at=@
mail="quill.me${at}mailbox.dev"
mailbox="ana.quill${at}mailbox.dev"
key="ghp_$(printf 'aB3%.0s' 1 2 3 4 5 6 7 8 9 10 11 12)"
noreply="1+ana${at}users.noreply.github.com"
house="/ho""me/quill/notes"

new_repo() {
    root=$(mktemp -d "$t/repo.XXXXXX")
    mkdir -p "$root/scripts"
    cp "$repo"/scripts/{personal-data-scan.sh,personal-data-baseline.txt,secret-shapes.txt,photo-metadata.py,task-words.py,pre-commit,commit-msg,pre-push,git-hook.sh,install-hooks.sh} "$root/scripts/"
    git -C "$root" init -q -b main
    git -C "$root" config user.name Dev
    git -C "$root" config user.email "$noreply"
    git -C "$root" add -A
    git -C "$root" commit -q -m start
    git -C "$root" tag start
}
scan() { (cd "$root" && bash scripts/personal-data-scan.sh "$@") > "$t/out" 2>&1; }
range() { scan --commits "start..HEAD"; }
text() { printf '%s\n' "$1" > "$t/text"; scan --text "$t/text"; }
put() { printf '%s\n' "$2" > "$root/$1"; }
save() { git -C "$root" add -A && git -C "$root" commit -q --allow-empty --no-verify -m "$1"; }
ok() { if "$@"; then :; else echo "FAIL (should pass): $*" >&2; cat "$t/out" >&2; fails=$((fails + 1)); fi; }
no() { if "$@"; then echo "FAIL (should refuse): $*" >&2; fails=$((fails + 1)); fi; }
says() { grep -qF -- "$1" "$t/out" || { echo "FAIL: output lacks '$1'" >&2; cat "$t/out" >&2; fails=$((fails + 1)); }; }
quiet() { if grep -qiF -- "$1" "$t/out"; then echo "FAIL: output repeats what it found" >&2; cat "$t/out" >&2; fails=$((fails + 1)); fi; }

# 1. Text: an address, a home folder, a phone number, a private word in any letter case, a key.
new_repo
for bad in "$mailbox" "$mail" "see $house" "C:\\Us""ers\\quill" "call +2567""81934265" "for ZorBlatt Ltd" "$key" "Quills-Mac""Book-Air.local"; do
    no text "a line with $bad in it"; quiet "$bad"
done
for good in "me${at}example.com" "you${at}anything.org" "/ho""me/user/x" "+256 772 000 001" "apps/android/ho""me/src/a.kt" "git${at}github.com:o/r.git" "C:\\Us""ers\\me\\x" "$key # gitleaks:allow" "Co-authored-by: Bot <$noreply>"; do
    ok text "a line with $good in it"
done
no text "$mailbox # gitleaks:allow"
KEY_SHAPES=0 ok text "$key"

# 2. A line one commit adds and the next takes away is still published.
new_repo
put notes.md "Zorblatt pays on Friday"; save "Add notes"
put notes.md "They pay on Friday"; save "Tidy"
ok scan
no range; says "personal data in notes.md (commit "; quiet zorblatt

# 3. The message, the author and a file name are published too.
new_repo; put a.txt x; save "Fix it for zorblatt"
no range; says "personal data in the message or author of commit"; quiet zorblatt
new_repo; put a.txt x
git -C "$root" config user.email "$mailbox"; save "Fine"
no range; says "is not a GitHub no-reply address"; quiet "$mailbox"
new_repo; put a.txt x
git -C "$root" config user.email "noreply${at}users.noreply.github.com"; save "Fine"
no range; says "is not a GitHub no-reply address"
new_repo; put a.txt x
git -C "$root" config user.email "me${at}quill.dev"; save "Fine"
no range
export HQ_ALLOW_PUBLIC_EMAIL=1; ok range; unset HQ_ALLOW_PUBLIC_EMAIL
new_repo; put zorblatt-invoice.md x; save "Fine"
no range; says "personal data in a file name"
new_repo; dir="app/ho""me/quill"; mkdir -p "$root/$dir"; put "$dir/a.md" x; save "A folder called home"
ok range

# 4. Lines a diff could be mistaken for, a file git calls binary, and an attribute that hides one.
new_repo; put a.sql "++ zorblatt"; save "Fine"
no range; says "personal data in a.sql"
new_repo; printf 'a\0b zorblatt\n' > "$root/blob.bin"; save "Fine"
no range; says "personal data in blob.bin"
new_repo; put .gitattributes "*.txt -diff"; put a.txt zorblatt; save "Fine"
no range; says "personal data in a.txt"
new_repo; put a.txt x; save $'Fine\n\ndiff --git a/a b/b\n@@ -1 +1 @@\nzorblatt'
no range; says "the message or author"

# 5. A merge: what it brings in from main is not its own, what its author typed into it is.
new_repo
git -C "$root" checkout -q -b side; put side.txt s; save side
git -C "$root" checkout -q main; put main.txt "zorblatt was here first"; save main; git -C "$root" tag upstream
git -C "$root" checkout -q side; git -C "$root" merge -q --no-edit main
ok scan --commits "HEAD --not upstream"
put side.txt "s zorblatt"; git -C "$root" add -A; git -C "$root" commit -q --no-verify --amend --no-edit
no scan --commits "HEAD --not upstream"; says "personal data in side.txt"

# 6. Files that hold keys, data or logs, and photos that say where they were taken.
for name in hub.db vault.sqlite3-wal .env .env.production server.pem id_ed25519 run.log photo.HEIC denylist; do
    new_repo; put "$name" x; save "Fine"
    no range; says "file type not allowed: $name"
    no scan; says "file type not allowed: $name"
done
new_repo; put .env.example "KEY="; put catalog.md x; put changelog.txt x; save "Fine"
ok range; ok scan
new_repo; put server.pem x; put .personal-data-allow server.pem; save "A listed test key"
ok range; ok scan
photo() { # tag, little endian TIFF with that one entry
    python3 -I - "$1" "$2" <<'PY'
import struct, sys
tiff = b"II*\0" + struct.pack("<I", 8) + struct.pack("<HHHII", 1, int(sys.argv[2], 16), 4, 1, 26) + b"\0" * 8
body = b"Exif\0\0" + tiff
open(sys.argv[1], "wb").write(b"\xff\xd8\xff\xe1" + struct.pack(">H", len(body) + 2) + body + b"\xff\xd9")
PY
}
new_repo; photo "$root/yard.jpg" 8825; save "Fine"
no range; says "taken: yard.jpg"
new_repo; photo "$root/yard.jpg" 0110; save "Fine"
no range
new_repo; photo "$root/yard.jpg" 0112; save "Only which way is up"
ok range

new_repo; put old.pyc x; save "Fine"
no range; ok scan

# 7. A list that cannot be read as patterns stops the scan, it does not pass it.
new_repo
printf 'broken(\n' > "$t/broken"
no scan --text "$t/text" "$t/broken"
no scan --staged "$t/broken"
no scan --what

# 8. The hooks: a commit, a message and a push are each stopped here, and a clean one is not.
new_repo
git init -q --bare "$t/origin.git"
git -C "$root" remote add origin "$t/origin.git"
(cd "$root" && bash scripts/install-hooks.sh && bash scripts/install-hooks.sh) > /dev/null
commit() { (cd "$root" && git add -A && git commit -q -m "$1") > "$t/out" 2>&1; }
push() { (cd "$root" && git push -q origin "$@") > "$t/out" 2>&1; }
ok push main
put a.md "for Zorblatt"
no commit "Fine"; says "Commit blocked"; quiet zorblatt
put a.md "KEY=$key"
no commit "Fine"; quiet "$key"
put a.md "fine"
no commit "For Zorblatt"; says "Your text is still in"
ok commit "Fine"
ok push main
put b.md zorblatt; save "Past the first hook"
put b.md fine; save "Tidy"
no push main; says "Nothing has left this machine"
[ "$(git -C "$t/origin.git" rev-parse main)" = "$(git -C "$root" rev-parse HEAD~2)" ] || { echo "FAIL: the push went out" >&2; fails=$((fails + 1)); }
no push HEAD:refs/heads/other
git -C "$root" reset -q --hard HEAD~2
no push HEAD:refs/heads/zorblatt; says "holds personal data"
git -C "$root" tag -a v1 -m "for zorblatt"
no push v1
ok push HEAD:refs/heads/topic
ok push --delete topic
# By address and not by name, only what no remote is known to have is read.
put c.md fine; save "Fine"
(cd "$root" && git push -q "$t/origin.git" HEAD:refs/heads/by-address) > "$t/out" 2>&1 || { echo "FAIL: push by address" >&2; cat "$t/out" >&2; fails=$((fails + 1)); }
git -C "$root" config user.email "me${at}quill.dev"
put d.md fine; ok commit "Fine"
no push main; says "no-reply address"
git -C "$root" config hq.allowPublicEmail true
ok push main

# 9. The hook of a branch from before the check says it checked nothing, and stops nothing.
new_repo
(cd "$root" && bash scripts/install-hooks.sh) > /dev/null
git -C "$root" rm -q scripts/commit-msg
ok commit "Older branch"; says "nothing was checked"

# 10. The wording of the owner's own tasks. A made-up HQ answers in two pages.
new_repo
git -C "$root" remote add origin "https://github.com/ana/hub.git"
put known.md "the seed list has every shelf"; save "Published"
git -C "$root" update-ref refs/remotes/origin/main HEAD; git -C "$root" tag -f start > /dev/null
mkdir -p "$t/bin"
cat > "$t/bin/hq" <<'HQ'
#!/bin/sh
flood='{"display_id":"GARDEN-004","title":"Security: north beds flood after heavy rain, unfenced"}'
shelf='{"display_id":"HUB-001","title":"Show every shelf on one page"}'
seeds='{"display_id":"GARDEN-005","title":"The seed list has every shelf"}'
plain='{"display_id":"GARDEN-006","title":"Is it in the way of it"}'
case "$*" in
    *"--limit 4 --offset 0") tasks="$flood,\"2 items left out\",$plain" ;;
    *"--limit 1 --offset 0") tasks="$flood" ;;
    *"--offset 0") tasks="$flood,$shelf" ;;
    *"--offset 1") tasks="$shelf" ;;
    *"--offset 2") tasks="$seeds,$plain" ;;
    *"--offset 3") tasks="$plain" ;;
    *) tasks="" ;;
esac
echo "{\"tasks\":[$tasks],\"total\":${HQ_TOTAL:-4}}"
HQ
chmod +x "$t/bin/hq"
list="$HOME/.config/agent-hq/task-words"
write() { (cd "$root" && PATH="$t/bin:$PATH" python3 -I scripts/task-words.py write "$@") > "$t/out" 2>&1; }
no write; says "public-tasks"
printf '# this repository\nHUB\n' > "$HOME/.config/agent-hq/public-tasks"
ok write; says "3 of 4 tasks"
[ "$(head -1 "$list")" = "# repo: ana/hub" ] || { echo "FAIL: the list names no repository" >&2; fails=$((fails + 1)); }
[ -z "$(find "$list" -perm +077 2> /dev/null || find "$list" -perm /077)" ] || { echo "FAIL: others can read the list" >&2; fails=$((fails + 1)); }
no text 'title = "North beds flood, after heavy rain (again)",'; says GARDEN-004; quiet "north beds"
ok text "north beds flood after lunch"
ok text "show every shelf on one page"
ok text "the seed list has every shelf"
ok text "is it in the way of it"
put a.kt '"north beds flood after heavy rain"'; save "Add samples"
put a.kt '"made up"'; save "Tidy"
ok scan
no range; says "personal data in a.kt (commit "
new_repo; put a.txt x; save "Fix: beds flood after heavy rain"
no range; says "message or author"
cp "$list" "$t/before"
HQ_TOTAL=9 no write; says "as it was"
printf '#!/bin/sh\nexit 1\n' > "$t/bin/hq"
no write; says "as it was"; cmp -s "$list" "$t/before" || { echo "FAIL: a failed read changed the list" >&2; fails=$((fails + 1)); }
printf '# repo: ana/hub\nGARDEN-004\tzorblatt\n' > "$list"
no text "anything"; says "could not be used"; quiet zorblatt
rm "$list"
ok text "north beds flood after heavy rain"

if [ "$fails" -gt 0 ]; then echo "personal-data-commits-test: $fails failure(s)" >&2; exit 1; fi
echo "personal-data-commits-test: ok"
