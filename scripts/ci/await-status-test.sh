#!/usr/bin/env bash
# Tests await-status.sh with a fake `gh` that prints what `gh api ... --jq` would. No network.
# Run: bash scripts/ci/await-status-test.sh
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
script=$here/await-status.sh
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
mkdir "$t/bin"

# The fake prints the next line of $FAKE_STATES on each call (the last line repeats), or fails on
# a line that says `ERR`. It also records its arguments so the test can check what was asked for.
cat > "$t/bin/gh" << 'FAKE'
#!/usr/bin/env bash
echo "$*" >> "$FAKE_DIR/calls"
n=$(cat "$FAKE_DIR/n" 2> /dev/null || echo 0)
total=$(wc -l < "$FAKE_DIR/states")
n=$((n + 1))
echo "$n" > "$FAKE_DIR/n"
[ "$n" -le "$total" ] || n=$total
line=$(sed -n "${n}p" "$FAKE_DIR/states")
[ "$line" != ERR ] || exit 1
printf '%s\n' "$line"
FAKE
chmod +x "$t/bin/gh"

fails=0
# check <want-exit> <states, one per line> <timeout> [expected polls]
check() {
    local want=$1 states=$2 timeout=$3 polls=${4:-}
    rm -f "$t/n" "$t/calls"
    printf '%s\n' "$states" > "$t/states"
    local got=0
    FAKE_DIR=$t PATH="$t/bin:$PATH" bash "$script" owner/repo abc123 "Some check (PR)" "$timeout" 0 > "$t/out" 2>&1 || got=$?
    local made
    made=$(wc -l < "$t/calls")
    if [ "$got" -ne "$want" ] || { [ -n "$polls" ] && [ "$made" -ne "$polls" ]; }; then
        echo "FAIL want exit $want after ${polls:-any} polls, got $got after $made, states: $(echo "$states" | paste -sd, -)" >&2
        cat "$t/out" >&2
        fails=$((fails + 1))
    else
        echo "ok   exit $got after $made polls  <- $(echo "$states" | paste -sd, -)"
    fi
}

check 0 "success" 5 1                       # green at once
check 1 "failure" 5 1                       # red is final, no waiting
check 1 "error" 5 1                         # so is an error
check 0 $'\npending\nsuccess' 30 3          # missing, then pending, then green
check 0 $'ERR\nERR\nsuccess' 30 3           # an API blip is not a failure
check 1 $'pending\nfailure' 30 2            # pending, then red
check 1 "" 0                                # never posted: the gate must not pass
check 1 "pending" 0                         # still pending at the deadline: not a pass

# The call asks for this commit's statuses and filters on the context, not on a substring.
grep -q "repos/owner/repo/commits/abc123/statuses" "$t/calls" || { echo "FAIL: wrong endpoint: $(cat "$t/calls")" >&2; fails=$((fails + 1)); }
grep -q "env.STATUS_CONTEXT" "$t/calls" || { echo "FAIL: the context is not matched exactly: $(cat "$t/calls")" >&2; fails=$((fails + 1)); }

# Wrong usage is exit 2, not a pass.
rc=0
bash "$script" owner/repo > /dev/null 2>&1 || rc=$?
[ "$rc" -eq 2 ] || { echo "FAIL: usage error should exit 2, got $rc" >&2; fails=$((fails + 1)); }

if [ "$fails" -ne 0 ]; then
    echo "$fails failure(s)" >&2
    exit 1
fi
echo "await-status: all cases passed"
