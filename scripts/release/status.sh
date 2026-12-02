#!/usr/bin/env bash
# Is main built? Prints main's head, the newest main release, and the latest Release runs, then says
# whether the head has a run. Needs `gh` signed in with read access to the repository.
#
#   scripts/release/status.sh [OWNER/REPO]     (default: the repository of the current directory)
#
# To start a Release when it says one is missing: scripts/release/status.sh --run
set -euo pipefail

run=0
if [ "${1:-}" = "--run" ]; then run=1; shift; fi
repo="${1:-$(gh repo view --json nameWithOwner --jq .nameWithOwner)}"

head=$(gh api "repos/$repo/commits/main" --jq '.sha')
echo "main head: ${head:0:7}  $(gh api "repos/$repo/commits/main" --jq '.commit.message | split("\n")[0]')"
echo "newest main release: $(gh api "repos/$repo/releases?per_page=20" --jq '[.[]|select(.tag_name|test("-main\\."))][0]|"\(.tag_name) at \(.target_commitish[0:7])"')"
echo
echo "latest Release runs:"
gh api "repos/$repo/actions/workflows/release.yml/runs?per_page=6" \
  --jq '.workflow_runs[]|"  #\(.run_number) \(.event) \(.status)/\(.conclusion // "-") \(.head_sha[0:7]) \(.created_at)"'
echo
n=$(gh api "repos/$repo/actions/workflows/release.yml/runs?head_sha=$head&per_page=1" --jq '.total_count')
if [ "$n" != "0" ]; then
  echo "main's head has a Release run."
  exit 0
fi
echo "main's head has NO Release run."
if [ "$run" = 1 ]; then
  gh workflow run release.yml --repo "$repo" --ref main
  echo "Started Release on main."
else
  echo "Start one with: scripts/release/status.sh --run $repo"
fi
