#!/usr/bin/env bash
# Tests workflow-policy.py against small workflow files: a good one passes, and each rule has a bad
# one that fails with that rule's name. No network.
# Run: bash scripts/ci/workflow-policy-test.sh
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
policy=$here/workflow-policy.py
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
fails=0

# case <name> <expected exit> <rule that must be named, or ->  with the workflow files on stdin as
# `=== file.yml` headed sections.
run_case() {
    local name=$1 want=$2 rule=$3
    local d=$t/$name
    mkdir -p "$d"
    awk -v d="$d" '/^=== /{f=d "/" $2; next} {print > f}'
    local got=0
    python3 -I "$policy" --fixtures --dir "$d" > "$t/out" 2>&1 || got=$?
    if [ "$got" -ne "$want" ]; then
        echo "FAIL $name: want exit $want, got $got" >&2
        cat "$t/out" >&2
        fails=$((fails + 1))
    elif [ "$rule" != - ] && ! grep -q "\[$rule\]" "$t/out"; then
        echo "FAIL $name: output does not name [$rule]" >&2
        cat "$t/out" >&2
        fails=$((fails + 1))
    else
        echo "ok   $name"
    fi
}

GOOD_CI='name: CI
on:
  pull_request:
  push:
permissions:
  contents: read
env:
  RUST_TOOLCHAIN: "1.98.1"
jobs:
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 10
    steps:
      - uses: taiki-e/install-action@aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa # v2
        with:
          tool: nextest@0.9.1,cargo-deny@0.18.0
      - run: echo hi
  ci-gate:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    needs: [build]
    steps:
      - run: echo gate'

run_case good 0 - << EOF_
=== ci.yml
$GOOD_CI
EOF_

run_case no-permissions 1 permissions << EOF_
=== other.yml
name: X
on: workflow_dispatch
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - run: echo
EOF_

run_case write-permissions 1 permissions << EOF_
=== other.yml
name: X
on: workflow_dispatch
permissions:
  contents: write
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - run: echo
EOF_

run_case no-timeout 1 timeout << EOF_
=== other.yml
name: X
on: workflow_dispatch
permissions: {}
jobs:
  a:
    runs-on: ubuntu-latest
    steps:
      - run: echo
EOF_

run_case pull-request-target 1 no-target << EOF_
=== other.yml
name: X
on: pull_request_target
permissions: {}
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - run: echo
EOF_

run_case self-hosted-on-pr 1 hosted << EOF_
=== other.yml
name: X
on: pull_request
permissions: {}
jobs:
  a:
    runs-on: [self-hosted, linux]
    timeout-minutes: 5
    steps:
      - run: echo
EOF_

run_case self-hosted-in-matrix-on-pr 1 hosted << EOF_
=== other.yml
name: X
on: pull_request
permissions: {}
jobs:
  a:
    runs-on: \${{ matrix.runner }}
    timeout-minutes: 5
    strategy:
      matrix:
        include:
          - runner: ubuntu-22.04
          - runner: my-box
    steps:
      - run: echo
EOF_

run_case self-hosted-off-pr-is-allowed 0 - << EOF_
=== other.yml
name: X
on: workflow_dispatch
permissions: {}
jobs:
  a:
    runs-on: [self-hosted, release]
    timeout-minutes: 5
    steps:
      - run: echo
EOF_

run_case write-on-pr 1 pr-no-write << EOF_
=== other.yml
name: X
on: pull_request
permissions: {}
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    permissions:
      pull-requests: write
    steps:
      - run: echo
EOF_

run_case secret-without-environment 1 secrets << EOF_
=== other.yml
name: X
on: workflow_dispatch
permissions: {}
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - run: echo
        env:
          KEY: \${{ secrets.SOME_KEY }}
EOF_

run_case secret-with-environment 0 - << EOF_
=== other.yml
name: X
on: workflow_dispatch
permissions: {}
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    environment: release
    steps:
      - run: echo
        env:
          KEY: \${{ secrets.SOME_KEY }}
EOF_

run_case github-token-is-not-a-secret 0 - << EOF_
=== other.yml
name: X
on: pull_request
permissions: {}
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - run: echo
        env:
          T: \${{ secrets.GITHUB_TOKEN }}
EOF_

run_case two-toolchains 1 toolchain << EOF_
=== a.yml
name: A
on: workflow_dispatch
permissions: {}
env:
  RUST_TOOLCHAIN: "1.98.1"
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - run: echo
=== b.yml
name: B
on: workflow_dispatch
permissions: {}
env:
  RUST_TOOLCHAIN: "1.97.0"
jobs:
  b:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - run: echo
EOF_

run_case unpinned-tool 1 tool-version << EOF_
=== ci.yml
${GOOD_CI/nextest@0.9.1/nextest}
EOF_

run_case job-outside-gate 1 gate << EOF_
=== ci.yml
$GOOD_CI
  extra:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - run: echo
EOF_

run_case continue-on-error 1 gate-cannot-lie << EOF_
=== ci.yml
${GOOD_CI/    runs-on: ubuntu-latest
    timeout-minutes: 10/    runs-on: ubuntu-latest
    continue-on-error: true
    timeout-minutes: 10}
EOF_

run_case cache-in-a-release 1 release-cache << 'EOF_'
=== release.yml
name: X
on: workflow_dispatch
permissions: {}
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: Swatinem/rust-cache@aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa # v2
EOF_

run_case bun-cached-in-a-release 1 release-cache << 'EOF_'
=== release.yml
name: X
on: workflow_dispatch
permissions: {}
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: oven-sh/setup-bun@aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa # v2
EOF_

run_case bun-not-cached-in-a-release 0 - << 'EOF_'
=== release.yml
name: X
on: workflow_dispatch
permissions: {}
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: oven-sh/setup-bun@aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa # v2
        with:
          no-cache: true
EOF_

run_case cache-when-called-by-release 1 release-cache << 'EOF_'
=== android.yml
name: X
on: workflow_dispatch
permissions: {}
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: actions/cache@aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa # v4
EOF_

run_case cache-only-outside-release 0 - << 'EOF_'
=== android.yml
name: X
on: workflow_dispatch
permissions: {}
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: actions/cache@aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa # v4
        if: ${{ !inputs.version }}
EOF_

run_case key-beside-gradle 1 signing-builds << 'EOF_'
=== sign.yml
name: X
on: workflow_dispatch
permissions: {}
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    environment: release
    steps:
      - run: ./gradlew assembleRelease
        env:
          KEY: ${{ secrets.KEY }}
EOF_

run_case key-beside-a-script 0 - << 'EOF_'
=== sign.yml
name: X
on: workflow_dispatch
permissions: {}
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    environment: release
    steps:
      - run: bash scripts/release/sign.sh cargo.json
        env:
          KEY: ${{ secrets.KEY }}
EOF_

run_case install-scripts-run 1 install-scripts << 'EOF_'
=== other.yml
name: X
on: workflow_dispatch
permissions: {}
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - run: bun install --frozen-lockfile && bun run build
EOF_

run_case sum-without-changes 1 gate-cannot-lie << EOF_
=== ci.yml
$GOOD_CI
  changes:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - run: echo
  sum:
    if: always()
    needs: [build]
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - run: echo
EOF_

# The real workflows follow the policy.
python3 -I "$policy" --dir "$here/../../.github/workflows" > /dev/null || { echo "FAIL: the repository's workflows break the policy" >&2; fails=$((fails + 1)); }

if [ "$fails" -ne 0 ]; then
    echo "$fails failure(s)" >&2
    exit 1
fi
echo "workflow-policy: all cases passed"
