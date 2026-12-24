#!/usr/bin/env bash
# Install the repo's git hooks into this clone (worktrees share them). Safe to re-run.
#   pre-commit  rustfmts staged Rust files, blocks personal data and keys in what is staged
#   commit-msg  the same check on the message
#   pre-push    the same check on every commit about to be published, and on who they say wrote them

set -euo pipefail

root=$(git rev-parse --show-toplevel)
hooks=$(git -C "$root" rev-parse --path-format=absolute --git-common-dir)/hooks
mkdir -p "$hooks"

# A copy of scripts/git-hook.sh and not a symlink: a symlink into a worktree that is later removed
# is a hook git skips without a word.
marker="# agent-hq hook"
for hook in pre-commit commit-msg pre-push; do
    target="$hooks/$hook"
    if [ -e "$target" ] && [ ! -L "$target" ] && ! grep -qxF "$marker" "$target"; then
        echo "Leaving $target alone: it is a file, not ours. Move it aside and re-run." >&2
        exit 1
    fi
done
for hook in pre-commit commit-msg pre-push; do
    target="$hooks/$hook"
    rm -f "$target"
    cp "$root/scripts/git-hook.sh" "$target"
    chmod +x "$target"
    echo "$hook hook installed: $target"
done
