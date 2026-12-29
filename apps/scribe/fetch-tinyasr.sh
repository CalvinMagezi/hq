#!/usr/bin/env bash
# Puts the pinned tinyasr source in apps/scribe/vendor, which git ignores. Only the code is fetched: the
# repository also holds more than a gigabyte of models, which the phone downloads for itself.
set -euo pipefail
cd "$(dirname "$0")"

repo=https://github.com/dkaraush/tinyasr
rev=8bdecc4d2bdd3eb53f3c7961372f8b102ea86dd0
dir=vendor/tinyasr

if [ "$(git -C "$dir" rev-parse HEAD 2>/dev/null || true)" = "$rev" ] && [ -f "$dir/src/lib.rs" ]; then
    exit 0
fi
rm -rf "$dir"
mkdir -p "$dir"
git -C "$dir" init -q
git -C "$dir" remote add origin "$repo"
git -C "$dir" sparse-checkout set --no-cone '/src/' '/include/' '/Cargo.toml' '/LICENSE' '/LICENSE-EXCEPTION.md' '/README.md'
git -C "$dir" fetch -q --depth 1 --filter=blob:none origin "$rev"
# A commit id names its whole content, so what is checked out is what was reviewed.
git -C "$dir" checkout -q "$rev"
