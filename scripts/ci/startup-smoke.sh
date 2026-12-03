#!/usr/bin/env bash
# Starts a built `hq` on every config fixture under crates/hq-cli/tests/fixtures/config/ and fails
# when it exits non-zero or rewrites the file. The fixtures are what the phone app's and the web
# setup's config writers produce; `hq --version` never reads the config, so a config that makes
# hq exit 1 on start passed every release check before this.
#
# Usage: scripts/ci/startup-smoke.sh <path-to-hq> [command prefix, e.g. "arch -x86_64"]
# The same check runs from `cargo nextest` as crates/hq-cli/tests/startup_after_config_writers.rs;
# this copy runs the release binary that ships.
set -euo pipefail

hq=${1:?usage: startup-smoke.sh <path-to-hq> [command prefix]}
shift || true
root=$(cd "$(dirname "$0")/../.." && pwd)
fixtures="$root/crates/hq-cli/tests/fixtures/config"
failed=0
count=0

for fixture in "$fixtures"/*.yaml; do
  count=$((count + 1))
  home=$(mktemp -d)
  cp "$fixture" "$home/config.yaml"
  # The environment the phone gives hq: nothing but its own home, config and profile.
  if out=$(env -i HOME="$home" TMPDIR="$home" HQ_PROFILE=mobile HQ_VAULT_PATH="$home/.vault" \
      HQ_CONFIG_PATH="$home/config.yaml" "$@" "$hq" config 2>&1) && grep -q "Config file:" <<<"$out" \
      && cmp -s "$fixture" "$home/config.yaml" && ! ls "$home" | grep -q "bak-broken"; then
    echo "ok   $(basename "$fixture")"
  else
    echo "FAIL $(basename "$fixture")" >&2
    echo "$out" | sed 's/^/     /' >&2
    failed=1
  fi
  rm -rf "$home"
done

[ "$count" -gt 0 ] || { echo "no config fixtures found in $fixtures" >&2; exit 1; }
exit "$failed"
