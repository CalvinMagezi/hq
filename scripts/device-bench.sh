#!/usr/bin/env bash
# Put a spare computer (a Mac) and a spare Android phone plugged into it to work as a test bench.
#
#   scripts/device-bench.sh setup   # tools, all inside one folder
#   scripts/device-bench.sh mac     # build main and run the whole test suite on real macOS
#   scripts/device-bench.sh phone   # build a test copy of the app and walk its made-up screens on the phone
#   scripts/device-bench.sh all     # the three in order (the default)
#
# Everything it downloads, builds and writes is under one folder, ~/Developer/hq-bench (HQ_BENCH_DIR):
# no shell profile, system setting or system-wide install changes. Delete the folder to undo it all.
# On the phone it installs one app, online.agenthq.app.test, which sits beside the real app with its own
# data, and removes it again at the end. It never touches any other app, and skips the phone when
# somebody seems to be using it. Screens shown are the debug build's made-up fixtures.
#
# Read the result in <folder>/latest.md. HQ_BENCH_REF picks what to test (default: main), HQ_BENCH_REPO
# where from (default: this checkout's origin).
# Exit status: 0 passed, 1 something failed, 3 nothing could be run. Run inside a sandbox, the tests named
# in sandbox_failures are listed apart and do not by themselves make the run a failed one.
# Works with the bash 3.2 that macOS ships.
set -u -o pipefail

BENCH="${HQ_BENCH_DIR:-$HOME/Developer/hq-bench}"
# By default, the repository this script was checked out from, read over https so no key is needed.
REPO_URL="${HQ_BENCH_REPO:-$(git -C "$(dirname "$0")" remote get-url origin 2>/dev/null | sed -E 's#^git@([^:]+):#https://\1/#')}"
REF="${HQ_BENCH_REF:-main}"
JOBS="${HQ_BENCH_JOBS:-2}"
MIN_FREE_GB="${HQ_BENCH_MIN_FREE_GB:-40}"
SRC="$BENCH/src"
TOOLS="$BENCH/tools"
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
OUT="$BENCH/results/$STAMP"

# The only package this script installs or removes. Not configurable on purpose.
PKG="online.agenthq.app.test"
ACTIVITY="$PKG/example.hq.spike.ShellActivity"

# The same versions CI builds with, checked by hash.
RUST_VERSION="1.98.1"
NEXTEST_VERSION="0.9.152"
NEXTEST_SHA256="2fadf57df4243e691f088ee3bff4f4ab9af16da0c95a1db84b5cb1685e098a76"
BUN_VERSION="1.3.14"
BUN_SHA256_X64="3e35ad6f53971a9834bf9e6786e2adf72b5f1921cc9a9c5fde073d2972944076" # the baseline build
# 19.0 on purpose: newer releases hand sdkmanager over to a second tool that downloads itself unchecked,
# writes outside this folder and reports usage.
CMDLINE_TOOLS_VERSION="19.0"
CMDLINE_TOOLS_REV="13114758"
CMDLINE_TOOLS_SHA1="c3e06a1959762e89167d1cbaa988605f6f7c1d24"

export RUSTUP_HOME="$BENCH/rustup"
export CARGO_HOME="$BENCH/cargo"
export CARGO_TARGET_DIR="$BENCH/target"
export BUN_INSTALL_CACHE_DIR="$BENCH/bun-cache"
export PATH="$CARGO_HOME/bin:$TOOLS:$PATH"
ANDROID_SDK="$BENCH/android-sdk"

say() { printf '%s\n' "$*"; }
# Whether a command's output holds a pattern. The output is read whole first: under pipefail, `cmd | grep -q`
# can report a match as a failure when grep leaves early.
has() { # pattern command...
  local out
  out="$("${@:2}" 2>/dev/null)"
  grep -q -- "$1" <<<"$out"
}
report() { printf '%s\n' "$*" >>"$OUT/report.md"; }
die() { say "device-bench: $*" >&2; exit 3; }

fetch() { # url file
  curl --fail --silent --show-error --location --retry 3 --max-time 900 -o "$2.part" "$1" && mv "$2.part" "$2"
}

check_sha() { # algorithm hash file
  local got
  got="$(shasum -a "$1" "$3" | awk '{print $1}')"
  [ "$got" = "$2" ] || { rm -f "$3"; die "download of $(basename "$3") does not match its hash"; }
}

free_gb() { df -Pk "$BENCH" | awk 'NR==2 {print int($4/1048576)}'; }

jdk_home() {
  local d
  for d in "${HQ_BENCH_JAVA_HOME:-}" /usr/local/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home \
    /opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home "$(/usr/libexec/java_home -v 17 2>/dev/null)"; do
    [ -n "$d" ] && [ -x "$d/bin/javac" ] && { printf '%s' "$d"; return 0; }
  done
  return 1
}

# The adb that already runs here: a second version would restart its server under whoever is using it.
find_adb() {
  local a
  for a in "${HQ_BENCH_ADB:-}" "$(command -v adb 2>/dev/null)" "$HOME/.local/opt/platform-tools/adb" \
    "$HOME/Library/Android/sdk/platform-tools/adb" /usr/local/bin/adb /opt/homebrew/bin/adb; do
    [ -n "$a" ] && [ -x "$a" ] && { printf '%s' "$a"; return 0; }
  done
  return 1
}

# ---------------------------------------------------------------- setup

setup_rust() {
  if [ ! -x "$CARGO_HOME/bin/rustup" ]; then
    local arch url
    case "$(uname -m)" in x86_64) arch=x86_64 ;; arm64) arch=aarch64 ;; *) die "unknown processor $(uname -m)" ;; esac
    url="https://static.rust-lang.org/rustup/dist/$arch-apple-darwin/rustup-init"
    fetch "$url" "$TOOLS/rustup-init" || die "could not download rustup"
    fetch "$url.sha256" "$TOOLS/rustup-init.sha256" || die "could not download the rustup hash"
    check_sha 256 "$(awk '{print $1}' "$TOOLS/rustup-init.sha256")" "$TOOLS/rustup-init"
    chmod +x "$TOOLS/rustup-init"
    "$TOOLS/rustup-init" -y --no-modify-path --default-toolchain none || die "rustup did not install"
  fi
  "$CARGO_HOME/bin/rustup" toolchain install "$RUST_VERSION" --profile minimal || die "Rust $RUST_VERSION did not install"
  "$CARGO_HOME/bin/rustup" default "$RUST_VERSION" >/dev/null || die "could not select Rust $RUST_VERSION"
  if ! has "$NEXTEST_VERSION" "$TOOLS/cargo-nextest" nextest --version; then
    fetch "https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-$NEXTEST_VERSION/cargo-nextest-$NEXTEST_VERSION-universal-apple-darwin.tar.gz" \
      "$TOOLS/nextest.tar.gz" || die "could not download cargo-nextest"
    check_sha 256 "$NEXTEST_SHA256" "$TOOLS/nextest.tar.gz"
    tar -xzf "$TOOLS/nextest.tar.gz" -C "$TOOLS" cargo-nextest || die "could not unpack cargo-nextest"
  fi
}

setup_bun() {
  [ "$("$TOOLS/bun" --version 2>/dev/null)" = "$BUN_VERSION" ] && return 0
  if [ "$(uname -m)" != x86_64 ]; then
    command -v bun >/dev/null 2>&1 || die "install bun first (only the Intel download is pinned here)"
    return 0
  fi
  fetch "https://github.com/oven-sh/bun/releases/download/bun-v$BUN_VERSION/bun-darwin-x64-baseline.zip" "$TOOLS/bun.zip" || die "could not download bun"
  check_sha 256 "$BUN_SHA256_X64" "$TOOLS/bun.zip"
  unzip -oqj "$TOOLS/bun.zip" 'bun-darwin-x64-baseline/bun' -d "$TOOLS" || die "could not unpack bun"
}

# Java tools write settings and caches under the home folder. Give them one inside the bench.
in_bench_home() { # command...
  mkdir -p "$BENCH/android-home"
  HOME="$BENCH/android-home" JAVA_TOOL_OPTIONS="-Duser.home=$BENCH/android-home" \
    ANDROID_USER_HOME="$BENCH/android-user" ANDROID_HOME="$ANDROID_SDK" GRADLE_USER_HOME="$BENCH/gradle" "$@"
}

# Only when a phone is plugged in: the Android tools are a large download.
setup_android() {
  local java tools="$ANDROID_SDK/cmdline-tools/$CMDLINE_TOOLS_VERSION"
  java="$(jdk_home)" || { say "no JDK 17 here, so the phone test cannot be built"; return 1; }
  if [ ! -x "$tools/bin/sdkmanager" ]; then
    fetch "https://dl.google.com/android/repository/commandlinetools-mac-${CMDLINE_TOOLS_REV}_latest.zip" \
      "$TOOLS/cmdline-tools.zip" || die "could not download the Android tools"
    check_sha 1 "$CMDLINE_TOOLS_SHA1" "$TOOLS/cmdline-tools.zip"
    rm -rf "$TOOLS/cmdline-tools" "$tools"
    unzip -oq "$TOOLS/cmdline-tools.zip" -d "$TOOLS" || die "could not unpack the Android tools"
    mkdir -p "$ANDROID_SDK/cmdline-tools"
    mv "$TOOLS/cmdline-tools" "$tools"
  fi
  if [ ! -d "$ANDROID_SDK/platforms/android-36" ] || [ ! -d "$ANDROID_SDK/build-tools/36.0.0" ]; then
    # Accepts Google's Android SDK licences for the person running this.
    yes | JAVA_HOME="$java" in_bench_home "$tools/bin/sdkmanager" --sdk_root="$ANDROID_SDK" --licenses >/dev/null 2>&1
    JAVA_HOME="$java" in_bench_home "$tools/bin/sdkmanager" --sdk_root="$ANDROID_SDK" \
      "platforms;android-36" "build-tools;36.0.0" || die "the Android platform did not install"
  fi
}

setup() {
  setup_rust
  setup_bun
  if find_adb >/dev/null; then setup_android || true; fi
}

# ---------------------------------------------------------------- source

checkout() {
  [ -n "$REPO_URL" ] || die "run it from a checkout, or name the repository in HQ_BENCH_REPO"
  # Only the newest commit: the history is most of the download, and a slow link drops it halfway.
  [ -d "$SRC/.git" ] || git init --quiet "$SRC" || die "cannot make $SRC"
  # A power cut in the middle of git leaves lock files that would stop every later run. The bench lock is
  # ours by now, so nothing else is using them.
  rm -f "$SRC/.git/index.lock" "$SRC/.git/shallow.lock" "$SRC/.git/config.lock" "$SRC/.git/HEAD.lock"
  git -C "$SRC" remote remove origin 2>/dev/null
  git -C "$SRC" remote add origin "$REPO_URL"
  local try
  for try in 1 2 3; do
    git -C "$SRC" fetch --quiet --depth 1 origin "$REF" && break
    [ "$try" = 3 ] && die "could not fetch $REF from $REPO_URL"
    sleep 20
  done
  git -C "$SRC" checkout --quiet --force --detach FETCH_HEAD || die "could not check out $REF"
}

# ---------------------------------------------------------------- mac

# A sandbox cannot start inside another on macOS, so tests of HQ's own sandbox fail there for that reason alone.
inside_sandbox() {
  command -v sandbox-exec >/dev/null 2>&1 && ! sandbox-exec -p '(version 1)(allow default)' true >/dev/null 2>&1
}

# Tests seen to fail inside a helper's sandbox on a Mac and pass on a Mac with none: it refuses `ps` and a
# sandbox inside a sandbox. They still run. Named one by one, so any other failure stands out, and only
# for a run that is inside a sandbox. Take a name out when the test no longer needs what is refused.
sandbox_failures() {
  cat <<'LIST'
hq-agent bash_sandbox::tests::required_sandbox_runs_real_commands_with_spaced_paths
hq-agent bash_sandbox::tests::seatbelt_allows_work_but_blocks_masked_reads
hq-agent bash_sandbox::tests::seatbelt_keeps_a_command_off_the_hosts_socket_and_token
hq-agent bash_sandbox::tests::seatbelt_lets_a_command_read_a_read_only_directory_but_not_write_into_it
hq-cli::bin/hq commands::processes::tests::real::a_program_gets_time_to_finish_and_no_more_than_that
hq-cli::space_status a_pane_calls_space_status_with_the_secret_its_host_holds_for_it
hq-desktop helpers::tests::try_it::a_real_host_runs_a_try_and_a_stop_removes_it
hq-desktop terminals::procs::tests::the_real_process_list_can_be_read
hq-desktop::handover a_running_agent_is_found_with_its_real_folder_and_the_line_that_continues_it
hq-desktop::terminals_agents a_pane_with_claude_in_it_reads_as_working_and_a_plain_one_does_not
hq-host::attach a_viewer_that_stops_reading_is_cut_loose_and_the_pane_carries_on
LIST
}

# Splits the failures into the ones to look at and the known ones.
split_failures() { # all-failures inside-sandbox(0|1) new-out known-out
  if [ "$2" = 1 ]; then
    grep -Fxv -f <(sandbox_failures) "$1" >"$3"
    grep -Fx -f <(sandbox_failures) "$1" >"$4"
  else
    cp "$1" "$3"
    : >"$4"
  fi
}

# Adds a list of tests to the report, if there is one.
report_list() { # heading file
  [ -s "$2" ] || return 0
  report ""
  report "$1 ($(wc -l <"$2" | tr -d ' ')):"
  head -60 "$2" | sed 's/^/- /' >>"$OUT/report.md"
}

failed_tests() { # log
  grep -E '^ *(FAIL|TIMEOUT|SIGSEGV|SIGABRT|SIGKILL|SIGBUS|SIGTRAP|ABORT) +\[' "$1" |
    sed -E 's/^.*\] +(\([ 0-9\/]+\) +)?//' | sort -u
}

remove_short_tmp() {
  [ -n "${SHORT_TMP:-}" ] && rm -rf "$SHORT_TMP"
  SHORT_TMP=""
}

run_mac() {
  report ""
  report "## Mac test suite"
  if [ "$(uname -s)" != Darwin ]; then report "Not run: this is not a Mac."; return 3; fi
  [ "$(free_gb)" -ge "$MIN_FREE_GB" ] || { report "Not run: under $MIN_FREE_GB GB free."; return 3; }
  ulimit -n 4096 2>/dev/null || ulimit -n "$(ulimit -Hn)" 2>/dev/null || true

  if ! (cd "$SRC/apps/hq-web" && bun install --frozen-lockfile --ignore-scripts && bun run build) >"$OUT/web.log" 2>&1; then
    report "**Failed: the web app did not build.** Log: $OUT/web.log"
    return 1
  fi

  # Tests get an empty home, so none can read or change the real one.
  mkdir -p "$BENCH/test-home"
  # Tests make unix sockets under the temporary folder, and macOS takes 103 bytes of path at most. The
  # usual one, or one a sandbox hands out, can be too deep: most tests then fail for that alone.
  if ! SHORT_TMP="$(mktemp -d /tmp/hqb.XXXXXX)"; then report "Not run: cannot make a folder under /tmp."; return 3; fi
  SHORT_TMP="$(cd "$SHORT_TMP" && pwd -P)"
  local start mins code
  start="$(date +%s)"
  (cd "$SRC" && HOME="$BENCH/test-home" TMPDIR="$SHORT_TMP" HQ_REQUIRE_BUILT_APP=1 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 \
    nice -n 5 cargo nextest run --workspace --locked --profile ci --no-fail-fast --build-jobs "$JOBS" --color never) \
    >"$OUT/mac-tests.log" 2>&1
  code=$?
  mins=$((($(date +%s) - start) / 60))
  remove_short_tmp

  local summary previous="$BENCH/mac-failures.txt"
  summary="$(grep -E '^ *Summary +\[' "$OUT/mac-tests.log" | tail -1 | sed -E 's/^ *//')"
  if [ -z "$summary" ]; then
    report "**Failed: the tests did not build or did not finish** (exit $code, $mins min). Last lines:"
    report '```'
    tail -30 "$OUT/mac-tests.log" >>"$OUT/report.md"
    report '```'
    return 1
  fi
  report "$summary"
  report "Took $mins min with $JOBS build jobs."
  local sandboxed=0
  if inside_sandbox; then
    sandboxed=1
    report "Run inside a sandbox."
  fi
  failed_tests "$OUT/mac-tests.log" >"$OUT/mac-failures.txt"
  split_failures "$OUT/mac-failures.txt" "$sandboxed" "$OUT/mac-failures-new.txt" "$OUT/mac-failures-known.txt"
  report_list "Failing" "$OUT/mac-failures-new.txt"
  if [ -s "$OUT/mac-failures-new.txt" ] && [ -f "$previous" ]; then
    report ""
    report "New since the last run: $(comm -13 "$previous" "$OUT/mac-failures-new.txt" | wc -l | tr -d ' ')"
    comm -13 "$previous" "$OUT/mac-failures-new.txt" | head -40 | sed 's/^/- /' >>"$OUT/report.md"
  fi
  report_list "Known to fail inside a sandbox, nothing to do" "$OUT/mac-failures-known.txt"
  cp "$OUT/mac-failures.txt" "$previous"
  [ "$code" -eq 0 ] && return 0
  # Passed apart from the known ones. A run that failed and names no test is still a failure.
  [ -s "$OUT/mac-failures-known.txt" ] && [ ! -s "$OUT/mac-failures-new.txt" ]
}

# ---------------------------------------------------------------- phone

fixture_names() {
  local d="$SRC/apps/android/app/src/debug/kotlin/example/hq/spike/ui"
  # The `"name" ->` branches of each screen's fixture function. Usage figures are not screens of their own.
  cat "$d"/chat/*.kt "$d"/helpers/*.kt "$d"/inbox/*.kt "$d"/notes/*.kt "$d"/settings/*.kt "$d"/tasks/*.kt |
    grep -E '^[[:space:]]*"[a-z][a-z0-9-]*"(, *"[a-z0-9-]+")* *->' |
    sed -E 's/->.*//' | grep -oE '"[a-z0-9-]+"' | tr -d '"' | sort -u
}

A() { "$ADB" -s "$SERIAL" "$@"; }
# `</dev/null`: adb shell would otherwise swallow the list of screens the loop is reading.
S() { "$ADB" -s "$SERIAL" shell "$@" </dev/null 2>/dev/null | tr -d '\r'; }

# Screens that now open more than 30% and 500 ms slower than when last measured. A debug build takes about
# two seconds to start cold, so a fixed limit would flag every screen or none.
slower_than_last() { # last now
  awk -F'\t' 'FNR==NR { last[$1]=$3; next }
    $2=="shown" && ($1 in last) && last[$1]+0>0 && $3-last[$1]>500 && $3>last[$1]*1.3 {
      printf "- %s: %s ms, was %s ms\n", $1, $3, last[$1] }' "$1" "$2"
}

median_ms() { # screens
  awk -F'\t' '$2=="shown" && $3+0>0 {print $3}' "$1" | sort -n | awk '{v[NR]=$1} END {if (NR) print v[int((NR+1)/2)]}'
}

front_app() {
  S dumpsys activity activities | grep -m1 -E 'mResumedActivity|topResumedActivity' | grep -oE ' [A-Za-z0-9_.]+/' | head -1 | tr -d ' /'
}

screen_on() { has 'mWakefulness=Awake' S dumpsys power; }

# shellcheck disable=SC2329 # run through has
keyguard_policy() { grep -A4 'KeyguardServiceDelegate' <<<"$(S dumpsys window policy)"; }

locked() {
  has 'mKeyguardShowing=true' S dumpsys activity activities || has 'showing=true' keyguard_policy
}

# How long since somebody touched the phone, in milliseconds. Empty when the phone does not say.
idle_ms() {
  S dumpsys power | grep -m1 -E ' lastUserActivityTime=' | sed -nE 's/.*\(([0-9]+) ms ago\).*/\1/p'
}

# Sets PHONE_BUSY to why the phone is somebody's right now, or returns 1 when it is free. Free: the screen is
# off or locked (the lock is handled by the caller), or it shows home or our own copy, or nobody has touched
# it for ten minutes, which covers a screen that stays on while charging.
phone_busy() {
  local front idle
  screen_on || return 1
  locked && return 1
  front="$(front_app)"
  [ -n "$front" ] && { [ "$front" = "$HOME_APP" ] || [ "$front" = "$PKG" ]; } && return 1
  idle="$(idle_ms)"
  [ -n "$idle" ] && [ "$idle" -ge "${HQ_BENCH_IDLE_MS:-600000}" ] && return 1
  PHONE_BUSY="${front:-something} is open and it was touched in the last 10 minutes"
  return 0
}

leave_phone_as_found() {
  [ "${TOUCHED:-0}" = 1 ] || return 0
  TOUCHED=0
  A uninstall "$PKG" >/dev/null 2>&1
  [ "${WAS_ON:-1}" = 0 ] && S input keyevent KEYCODE_SLEEP >/dev/null
  return 0
}

# shellcheck disable=SC2329 # run by the trap in main
cleanup() {
  leave_phone_as_found
  remove_short_tmp
  rm -rf "$BENCH/lock"
}

run_phone() {
  report ""
  report "## Phone screen walk"
  ADB="$(find_adb)" || { report "Not run: no adb on this computer."; return 3; }
  local ready
  ready="$("$ADB" devices 2>/dev/null | awk '$2=="device" {print $1}')"
  if [ -n "${HQ_BENCH_PHONE:-}" ]; then ready="$(printf '%s\n' "$ready" | grep -x "$HQ_BENCH_PHONE")"; fi
  case "$(printf '%s' "$ready" | grep -c .)" in
  0) report "Not run: no phone is plugged in and authorised."; return 3 ;;
  1) SERIAL="$ready" ;;
  *) report "Not run: more than one phone. Name one in HQ_BENCH_PHONE."; return 3 ;;
  esac
  # Asked before the long build too, so a busy phone does not cost half an hour.
  HOME_APP="$(S cmd package resolve-activity --brief -a android.intent.action.MAIN -c android.intent.category.HOME | tail -1 | cut -d/ -f1)"
  if phone_busy; then report "Not run: the phone is in use ($PHONE_BUSY)."; return 3; fi
  setup_android || { report "Not run: no JDK 17 on this computer."; return 3; }
  [ "$(free_gb)" -ge 10 ] || { report "Not run: under 10 GB free."; return 3; }

  local java apk
  java="$(jdk_home)"
  if ! (cd "$SRC/apps/android" && JAVA_HOME="$java" in_bench_home nice -n 5 ./gradlew --no-daemon --max-workers="$JOBS" :app:assembleDebug \
    "-Phq.appId=$PKG" -Phq.port=5679) >"$OUT/android-build.log" 2>&1; then
    report "**Failed: the test copy did not build.** Log: $OUT/android-build.log"
    return 1
  fi
  apk="$(find "$SRC/apps/android/app/build/outputs/apk/debug" -name '*.apk' 2>/dev/null | head -1)"
  [ -n "$apk" ] || { report "**Failed: the build left no APK.**"; return 1; }

  local front
  if phone_busy; then report "Not run: the phone is in use ($PHONE_BUSY)."; return 3; fi
  WAS_ON=0
  screen_on && WAS_ON=1
  S input keyevent KEYCODE_WAKEUP >/dev/null
  S input keyevent KEYCODE_HOME >/dev/null
  sleep 2
  if locked; then
    [ "$WAS_ON" = 0 ] && S input keyevent KEYCODE_SLEEP >/dev/null
    report "Not run: the phone is locked. The walk needs a screen it can show on."
    return 3
  fi

  TOUCHED=1
  local model
  model="$(S getprop ro.product.model), Android $(S getprop ro.build.version.release)"
  A uninstall "$PKG" >/dev/null 2>&1 # our own copy, left by a run that was cut off
  if ! A install -t "$apk" >"$OUT/install.log" 2>&1; then
    report "**Failed: the phone would not install the test copy.** Log: $OUT/install.log"
    leave_phone_as_found
    return 1
  fi

  mkdir -p "$OUT/shots"
  local name since started ms shown=0 bad=0 total=0 stopped=""
  : >"$OUT/screens.tsv"
  for name in $(fixture_names); do
    total=$((total + 1))
    S input keyevent KEYCODE_WAKEUP >/dev/null
    S am force-stop "$PKG" >/dev/null
    front="$(front_app)"
    if locked || { [ -n "$front" ] && [ "$front" != "$HOME_APP" ] && [ "$front" != "$PKG" ]; }; then
      stopped="Stopped before '$name': somebody took the phone (${front:-locked})."
      break
    fi
    since="$(S "date '+%m-%d %H:%M:%S.000'")"
    started="$(S am start -W -n "$ACTIVITY" --es fixture "$name")"
    ms="$(printf '%s\n' "$started" | sed -nE 's/^TotalTime: ([0-9]+)/\1/p')"
    sleep 2
    if has "Process: $PKG" A logcat -b crash -d -T "$since"; then
      bad=$((bad + 1))
      printf '%s\tcrashed\t%s\n' "$name" "${ms:-?}" >>"$OUT/screens.tsv"
      A logcat -b crash -d -T "$since" >"$OUT/crash-$name.log" 2>/dev/null
    elif [ "$(front_app)" != "$PKG" ]; then
      bad=$((bad + 1))
      printf '%s\tnot shown\t%s\n' "$name" "${ms:-?}" >>"$OUT/screens.tsv"
    else
      shown=$((shown + 1))
      printf '%s\tshown\t%s\n' "$name" "${ms:-?}" >>"$OUT/screens.tsv"
      A exec-out screencap -p >"$OUT/shots/$name.png" 2>/dev/null </dev/null
    fi
  done
  leave_phone_as_found

  local median slower="" last="$BENCH/screens-last.tsv"
  median="$(median_ms "$OUT/screens.tsv")"
  [ -s "$last" ] && slower="$(slower_than_last "$last" "$OUT/screens.tsv")"
  report "$shown of $total screens shown, $bad crashed or did not appear.${median:+ Typical time to open: $median ms.}"
  report "Phone: $model."
  [ -n "$stopped" ] && report "$stopped"
  if [ "$bad" -gt 0 ]; then
    report ""
    awk -F'\t' '$2!="shown" {printf "- %s: %s\n", $1, $2}' "$OUT/screens.tsv" >>"$OUT/report.md"
  fi
  if [ -n "$slower" ]; then
    report ""
    report "Much slower than the last run:"
    report "$slower"
  fi
  # Each screen keeps its newest measured time, so a run that stopped early does not lose the rest.
  touch "$last"
  awk -F'\t' '$2=="shown" {row[$1]=$0} END {for (n in row) print row[n]}' "$last" "$OUT/screens.tsv" >"$last.new" &&
    mv "$last.new" "$last"
  report ""
  report "Slowest to open:"
  sort -t"$(printf '\t')" -k3,3 -rn "$OUT/screens.tsv" | head -5 | awk -F'\t' '{printf "- %s: %s ms\n", $1, $3}' >>"$OUT/report.md"
  report ""
  report "Pictures: $OUT/shots"
  [ "$total" -gt 0 ] || { report "**Failed: no made-up screens were found in the source.**"; return 1; }
  [ "$bad" -eq 0 ] || return 1
  [ -z "$stopped" ] || return 3
}

# ---------------------------------------------------------------- run

# 1 beats 0 beats 3: any failure fails the run; a skipped half does not hide a passed one.
worst() { # a b
  if [ "$1" = 1 ] || [ "$2" = 1 ]; then echo 1; elif [ "$1" = 0 ] || [ "$2" = 0 ]; then echo 0; else echo 3; fi
}

main() {
  local what="${1:-all}"
  case "$what" in setup | mac | phone | all) ;; *) die "use: setup, mac, phone or all" ;; esac
  mkdir -p "$BENCH" "$TOOLS" || die "cannot make $BENCH"
  # One run at a time: two would fight over the build folder and the phone.
  if ! mkdir "$BENCH/lock" 2>/dev/null; then
    # By name, not only by number: after a restart the old number can belong to any program.
    has 'device-bench' ps -p "$(cat "$BENCH/lock/pid" 2>/dev/null)" -o command= && die "a run is already going"
  fi
  echo $$ >"$BENCH/lock/pid"
  trap cleanup EXIT
  trap 'exit 1' INT TERM HUP

  if [ "$what" = setup ]; then setup; exit 0; fi

  # Keep the computer awake for as long as this run lasts, without changing its sleep settings.
  command -v caffeinate >/dev/null 2>&1 && { caffeinate -i -w $$ >/dev/null 2>&1 & }

  mkdir -p "$OUT"
  checkout
  report "# Test bench run $STAMP"
  report ""
  report "Source: $REF at $(git -C "$SRC" rev-parse --short HEAD)"

  local result=3 code
  if [ "$what" = mac ] || [ "$what" = all ]; then
    setup_rust
    setup_bun
    run_mac
    code=$?
    result="$(worst "$result" $code)"
  fi
  if [ "$what" = phone ] || [ "$what" = all ]; then
    run_phone
    code=$?
    result="$(worst "$result" $code)"
  fi
  cp "$OUT/report.md" "$BENCH/latest.md"
  cat "$OUT/report.md"
  exit "$result"
}

main "$@"
