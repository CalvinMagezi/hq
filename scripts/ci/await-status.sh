#!/usr/bin/env bash
# Waits for a commit status (the kind a workflow posts with `gh api .../statuses/<sha>`) to turn
# green, and fails if it turns red or never shows up.
#
# CI uses it so the one required check, `CI gate`, also covers the private-denylist scan of a pull
# request (personal-data-pr.yml). That scan runs in a separate workflow because it holds a secret,
# and a separate workflow's status blocks a merge only when it is listed as a required check in the
# repository settings. Waiting for it here makes the gate enough on its own.
#
# Usage: bash scripts/ci/await-status.sh <owner/repo> <sha> <context> [timeout-seconds] [interval-seconds]
#   Exit 0 when the newest status with that context is `success`.
#   Exit 1 when it is `failure` or `error`, or when nothing final appeared before the timeout.
#   Defaults: 600 seconds, polling every 15. Needs the `gh` CLI and a token with `statuses: read`.
set -uo pipefail

if [ "$#" -lt 3 ] || [ "$#" -gt 5 ]; then
    echo "usage: await-status.sh <owner/repo> <sha> <context> [timeout-seconds] [interval-seconds]" >&2
    exit 2
fi
repo=$1
sha=$2
export STATUS_CONTEXT=$3
timeout=${4:-600}
interval=${5:-15}

deadline=$((SECONDS + timeout))
state=""
while :; do
    # The API lists the newest status first, so the first match is the current state of the context.
    # A failed call counts as "not there yet": a blip must not fail a merge, and the timeout still ends it.
    state=$(gh api "repos/$repo/commits/$sha/statuses?per_page=100" \
        --jq '[.[] | select(.context == env.STATUS_CONTEXT)][0].state // ""' 2> /dev/null) || state=""
    case "$state" in
        success)
            echo "'$STATUS_CONTEXT' passed on $sha"
            exit 0
            ;;
        failure | error)
            echo "'$STATUS_CONTEXT' is $state on $sha; see the run it links to" >&2
            exit 1
            ;;
    esac
    if [ "$SECONDS" -ge "$deadline" ]; then
        echo "'$STATUS_CONTEXT' was ${state:-missing} on $sha after ${timeout}s; nothing was checked, so the gate does not pass." >&2
        echo "It is posted by the 'Personal-data scan (pull requests)' workflow; re-run the CI workflow once that has finished." >&2
        exit 1
    fi
    echo "waiting for '$STATUS_CONTEXT' (now: ${state:-missing})"
    sleep "$interval"
done
