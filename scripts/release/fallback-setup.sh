#!/usr/bin/env bash
# The whole fallback-signing ceremony in one command, for the owner to run once on their own
# machine. After it, `install.sh` works on a Mac with no Homebrew and no minisign (it checks the
# release's second signature with the system openssl; docs/UPDATE_SYSTEM.md, "Trust root").
#
#   scripts/release/fallback-setup.sh            # from a clean checkout of main
#   scripts/release/fallback-setup.sh --rotate   # replace a key already in place
#
# It needs `gh` signed in as someone who can set this repository's secrets, and `openssl`. It:
#   1. makes the ECDSA P-256 key in a private temporary folder (never in the repository),
#   2. stores the private half as the repository secret FALLBACK_SIGNING_KEY, then deletes it,
#   3. writes release/fallback-signing.pub and the matching FALLBACK_PUBKEY line in install.sh,
#   4. commits both on a new branch and opens a pull request.
# The secret is set before the pull request exists, so a release made after the merge always has
# the key to sign with (the release job requires the second signature once the public key is in).
# Nothing here is irreplaceable: a lost key is replaced by running this again with --rotate.
set -euo pipefail

rotate=0
case "${1:-}" in
    "") ;;
    --rotate) rotate=1 ;;
    *) echo "usage: fallback-setup.sh [--rotate]" >&2; exit 2 ;;
esac

root=$(git rev-parse --show-toplevel)
cd "$root"
install_sh=apps/site/public/install.sh
fail() { echo "fallback-setup: $*" >&2; exit 1; }

command -v gh > /dev/null || fail "gh is not installed"
command -v openssl > /dev/null || fail "openssl is not installed"
gh auth status > /dev/null 2>&1 || fail "gh is not signed in (gh auth login)"
[ -z "$(git status --porcelain)" ] || fail "the working tree is not clean; commit or stash first"
repo=$(gh repo view --json nameWithOwner --jq .nameWithOwner)

current=$(sed -n 's/^FALLBACK_PUBKEY="\(.*\)"$/\1/p' "$install_sh")
if [ -n "$current" ] && [ "$rotate" -eq 0 ]; then
    fail "a fallback key is already in $install_sh; pass --rotate to replace it"
fi

work=$(mktemp -d)
cleanup() {
    if command -v shred > /dev/null; then shred -u "$work"/private.pem 2> /dev/null || true; fi
    rm -rf "$work"
}
trap cleanup EXIT

# fallback-key.sh refuses to overwrite a key, to write inside the repository, or to leave the key
# readable by others; on a rotate it replaces release/fallback-signing.pub.
bash scripts/release/fallback-key.sh "$work/private.pem" > "$work/ceremony.txt"
b64=$(sed -n 's/^     FALLBACK_PUBKEY="\(.*\)"$/\1/p' "$work/ceremony.txt")
[ -n "$b64" ] || fail "the key ceremony printed no public key"

echo "==> Storing the private key as $repo secret FALLBACK_SIGNING_KEY"
gh secret set FALLBACK_SIGNING_KEY --repo "$repo" < "$work/private.pem"

echo "==> Writing the public key into $install_sh"
awk -v key="$b64" '/^FALLBACK_PUBKEY=".*"$/ { print "FALLBACK_PUBKEY=\"" key "\""; next } { print }' \
    "$install_sh" > "$work/install.sh"
cat "$work/install.sh" > "$install_sh"
grep -qxF "FALLBACK_PUBKEY=\"$b64\"" "$install_sh" || fail "install.sh did not take the key"

# The same check the site build runs: install.sh must carry exactly the committed public key.
mkdir "$work/site"
cp "$install_sh" apps/site/public/install.ps1 "$work/site/"
bash scripts/check-site-install-scripts.sh "$work/site"

branch="fallback-signing-key-$(date +%Y%m%d%H%M%S)"
git checkout -q -b "$branch"
git add release/fallback-signing.pub "$install_sh"
git commit -q -m "Release: turn on the second signature, so install.sh works on a Mac with no Homebrew

The key is stored as the repository secret FALLBACK_SIGNING_KEY (scripts/release/fallback-setup.sh)."
git push -q -u origin "$branch"
gh pr create --fill --body "Turns on the release's second (ECDSA) signature. The private key is the repository secret \`FALLBACK_SIGNING_KEY\`, set by \`scripts/release/fallback-setup.sh\` before this pull request was opened. After the merge, the next release carries \`.ecdsa\` files and \`install.sh\` verifies with the system openssl on a Mac with no Homebrew.

Not yet done at merge: nothing. To check it, run the install line on a Mac with no minisign."
echo "==> Done. Merge the pull request above; the next release carries the second signature."
