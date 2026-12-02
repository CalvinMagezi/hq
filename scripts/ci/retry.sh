#!/usr/bin/env bash
# Run a command, and run it again when it fails, up to a few times.
#
#   scripts/ci/retry.sh ./gradlew :app:assembleRelease
#   RETRY_TRIES=5 RETRY_DELAY=20 scripts/ci/retry.sh bun install --frozen-lockfile
#
# For steps whose usual failure is a registry or CDN dropping a download (Maven Central, npm,
# crates.io). A real failure, such as a compile error or a failing test, fails the same way each
# time and costs only the extra attempts, so use it on fetch-heavy steps and not on test runs.
# The last attempt's exit code is returned.
set -u

tries="${RETRY_TRIES:-3}"
delay="${RETRY_DELAY:-15}"

[ "$#" -gt 0 ] || { echo "usage: retry.sh <command> [args...]" >&2; exit 2; }

attempt=1
while :; do
  "$@" && exit 0
  code=$?
  if [ "$attempt" -ge "$tries" ]; then
    echo "retry.sh: '$1' failed $attempt time(s), giving up (exit $code)" >&2
    exit "$code"
  fi
  wait=$((delay * attempt))
  echo "retry.sh: '$1' failed (exit $code), attempt $attempt of $tries; retrying in ${wait}s" >&2
  sleep "$wait"
  attempt=$((attempt + 1))
done
