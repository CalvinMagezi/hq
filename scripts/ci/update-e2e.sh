#!/usr/bin/env bash
# End-to-end rehearsal of the signed update path on a throwaway Linux x86_64 machine.
#
#   HQ_UPDATE_E2E_DISPOSABLE=1 sudo -E env "PATH=$PATH" scripts/ci/update-e2e.sh
#
# What it drives is the real thing: deploy/install.sh, the root-owned wrapper the systemd unit runs
# (deploy/update/hq-updater), the real updater code (`hq_update::cli::run`, the call behind
# `hq update`), real minisign signatures made by scripts/release/{package,sign,channel}.sh with a
# throwaway key, a real tar download over loopback http, and real setpriv or runuser to drop to the
# hq user. Only three things are stood in for:
#   - systemd: a `systemctl` shim in /usr/local/bin (the wrapper pins PATH, so it must live there)
#     that starts or stops a tiny /health server. The unit files are checked by
#     `systemd-analyze verify` when it exists, but never run by a service manager here.
#   - the program: crates/hq-update/examples/e2e_hq.rs, built once per fake release with that
#     release's version (E2E_VERSION). It carries the real updater and the `update-db` command and
#     answers `install` and `notify-restart` with the minimum, so no release needs all of HQ built.
#   - the host: it must be disposable. The script refuses to run when it finds an existing hq user,
#     /etc/hq, /opt/hq, /var/lib/hq-update or /usr/local/bin/hq, and removes what it made on exit.
#
# Cases: a wrong key is refused, a good install lands, a signed update lands, a tampered download is
# refused with nothing changed, a release that starts but fails its health check is rolled back and
# blocked, a manual rollback works, a re-run of the installer keeps its settings and leaves the
# installed program alone, and a symlinked /usr/local/bin/hq is refused by both root scripts.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo_root=$(cd "$here/../.." && pwd)
cd "$repo_root"

die() { echo "update-e2e: $*" >&2; exit 1; }
step() { echo "==> $*"; }
pass() { echo "    ok: $*"; }
fail() { echo "    FAIL: $*" >&2; failures=$((failures + 1)); }
failures=0

[ "${HQ_UPDATE_E2E_DISPOSABLE:-}" = 1 ] ||
    die "this installs a user, /etc/hq, /opt/hq and /usr/local/bin/{hq,systemctl}. Run it only on a throwaway machine, with HQ_UPDATE_E2E_DISPOSABLE=1"
[ "$(uname -s)" = Linux ] && [ "$(uname -m)" = x86_64 ] || die "Linux x86_64 only (the release format requires a linux-x86_64 build)"
[ "$(id -u)" -eq 0 ] || die "run as root"
for tool in cargo minisign jq python3 curl tar flock setpriv sha256sum strip; do
    command -v "$tool" > /dev/null || die "$tool is required"
done
for path in /etc/hq /opt/hq /var/lib/hq-update /usr/local/bin/hq /usr/local/bin/systemctl /usr/local/lib/hq /usr/local/lib/hq-e2e /usr/local/share/hq; do
    [ ! -e "$path" ] && [ ! -L "$path" ] || die "$path already exists: this is not a clean machine"
done
id hq > /dev/null 2>&1 && die "user hq already exists: this is not a clean machine"

# Hosted CI images leave /usr/local/bin writable by everyone. install.sh and the unit's wrapper
# refuse to run a root program from such a folder, rightly, so a clean machine for this test is one
# where only root can write there. The old mode is put back on exit.
bin_mode=$(stat -c %a /usr/local/bin)
[ $((8#$bin_mode & 8#022)) -eq 0 ] || chmod go-w /usr/local/bin

work=$(mktemp -d /tmp/hq-update-e2e.XXXXXX)
site="$work/site"
lib=/usr/local/lib/hq-e2e
repo=acme/hq
port=$((20000 + RANDOM % 20000))
base="http://127.0.0.1:$port"
server_pid=""
mkdir -p "$site"

cleanup() {
    set +e
    [ -z "$server_pid" ] || kill "$server_pid" 2> /dev/null
    [ -f "$lib/health.pid" ] && kill "$(cat "$lib/health.pid")" 2> /dev/null
    rm -rf /etc/hq /opt/hq /var/lib/hq-update /usr/local/lib/hq /usr/local/share/hq "$lib" \
        /usr/local/bin/hq /usr/local/bin/systemctl /etc/systemd/system/hq.service \
        /etc/systemd/system/hq.service.d /etc/systemd/system/hq-update.service \
        /etc/systemd/system/hq-update.timer "$work"
    userdel hq 2> /dev/null
    chmod "$bin_mode" /usr/local/bin
    rm -f /etc/systemd/system/hq.service.bak
}
trap cleanup EXIT

# ---- the stand-ins -----------------------------------------------------------------------------

mkdir -p "$lib"
chmod 755 "$lib"

# What hq.service would answer: the installed binary's own version line, so a swapped file shows
# up in /health exactly as it does on a real host. A build time containing "broken" answers 503.
cat > "$lib/health.py" <<'PY'
import http.server, json, re, subprocess

class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        out = subprocess.run(["/usr/local/bin/hq", "--version"], capture_output=True, text=True).stdout
        m = re.match(r"hq (\S+) \((\w+) (\S+)\)", out)
        if self.path != "/health" or not m or "broken" in m.group(3):
            self.send_response(503); self.end_headers(); return
        body = json.dumps({"status": "ok", "service": "agent-hq", "version": m.group(1),
                           "git_sha": m.group(2), "build_time": m.group(3)}).encode()
        self.send_response(200); self.send_header("Content-Type", "application/json"); self.end_headers()
        self.wfile.write(body)
    def log_message(self, *a): pass

http.server.HTTPServer(("127.0.0.1", 5678), H).serve_forever()
PY

cat > /usr/local/bin/systemctl <<'SH'
#!/bin/sh
# Test shim. Only the calls install.sh and the updater make are understood.
lib=/usr/local/lib/hq-e2e
echo "$*" >> "$lib/systemctl.log"
stop_health() { [ -f "$lib/health.pid" ] && kill "$(cat "$lib/health.pid")" 2>/dev/null; rm -f "$lib/health.pid"; sleep 0.3; }
unit=""; for a in "$@"; do unit=$a; done
case "$1" in
    stop) case "$unit" in hq|hq.service) stop_health ;; esac ;;
    restart|start)
        case "$unit" in hq|hq.service)
            stop_health
            setsid python3 "$lib/health.py" > /dev/null 2>&1 < /dev/null &
            echo $! > "$lib/health.pid"
            sleep 0.7 ;;
        esac ;;
    is-active) exit 3 ;;
esac
exit 0
SH
chmod 755 /usr/local/bin/systemctl

# ---- a throwaway signing key and a release server ---------------------------------------------

minisign -G -W -f -p "$work/pub" -s "$work/sec" > /dev/null
minisign -G -W -f -p "$work/wrong.pub" -s "$work/wrong.sec" > /dev/null
export MINISIGN_KEY MINISIGN_PASSWORD=""
MINISIGN_KEY=$(cat "$work/sec")
mkdir "$work/web"
echo '<html></html>' > "$work/web/index.html"
echo '//sw' > "$work/web/sw.js"
echo '{}' > "$work/web/manifest.json"
root="$site/$repo/releases/download"
seq=1000

target_dir=${CARGO_TARGET_DIR:-target}
# build_hq <version> [built-time-token]: the stand-in program for one fake release, in $work/hq-<version>.
build_hq() {
    local ver=$1 built=${2:-2026-01-01T00:00:00Z} sha
    sha=$(printf '%s' "$ver" | sha1sum | cut -c1-40)
    E2E_VERSION=$ver E2E_SHA=$sha E2E_BUILT=$built cargo build --quiet -p hq-update --example e2e_hq
    strip -o "$work/hq-$ver" "$target_dir/debug/examples/e2e_hq"
}

# publish <version> [built-time-token]: builds, packages, signs and points channel-main at a release.
publish() {
    local ver=$1 built=${2:-2026-01-01T00:00:00Z} sha out
    sha=$(printf '%s' "$ver" | sha1sum | cut -c1-40)
    build_hq "$ver" "$built"
    out="$root/v$ver"
    bash scripts/release/package.sh --version "$ver" --git-sha "$sha" --channel main \
        --bin "linux-x86_64=$work/hq-$ver" --web-dist "$work/web" --out "$out" > /dev/null
    bash scripts/release/sign.sh "$out/manifest.json"
    seq=$((seq + 1))
    mkdir -p "$root/channel-main"
    RELEASE_BASE_URL="$base" bash scripts/release/channel.sh --channel main --repo "$repo" \
        --manifest "$out/manifest.json" --seq "$seq" --out "$root/channel-main/channel-main.json"
    bash scripts/release/sign.sh "$root/channel-main/channel-main.json"
}

(cd "$site" && exec python3 -m http.server "$port" --bind 127.0.0.1 > /dev/null 2>&1) &
server_pid=$!
sleep 1

installed_version() { /usr/local/bin/hq --version | awk '{print $2}'; }
health_version() { curl -fsS --max-time 3 http://127.0.0.1:5678/health 2> /dev/null | jq -r .version 2> /dev/null || echo none; }
installed_hash() { sha256sum /usr/local/bin/hq | cut -d' ' -f1; }
expect() { # description, then a command that must succeed
    local what=$1
    shift
    if "$@"; then pass "$what"; else fail "$what"; fi
}
expect_refused() { # description, then a command that must fail
    local what=$1
    shift
    if "$@" > "$work/last.out" 2>&1; then
        fail "$what (it succeeded)"
        sed 's/^/        /' "$work/last.out" | tail -5 >&2
    else
        pass "$what"
    fi
}

# ---- cases -------------------------------------------------------------------------------------

build_hq 1.0.0-main.0
bootstrap="$work/hq-1.0.0-main.0"
publish 1.0.0-main.1
install=(bash deploy/install.sh --repo "$repo" --channel main --base-url "$base")

step "an installer given the wrong key refuses the signed release and does not turn the updater on"
expect_refused "install.sh exits non-zero" "${install[@]}" --pubkey "$work/wrong.pub" --bootstrap-binary "$bootstrap"
expect "the program on disk is still the one bootstrapped" test "$(installed_hash)" = "$(sha256sum "$bootstrap" | cut -d' ' -f1)"
expect "the timer was never enabled" bash -c "! grep -q 'hq-update.timer' '$lib/systemctl.log'"

step "install with the right key"
"${install[@]}" --pubkey "$work/pub" --bootstrap-binary "$bootstrap" > "$work/install.out" 2>&1 || { tail -20 "$work/install.out" >&2; fail "install.sh failed"; }
expect "installed version is 1.0.0-main.1" test "$(installed_version)" = 1.0.0-main.1
expect "/health reports the same build" test "$(health_version)" = 1.0.0-main.1
expect "the timer is enabled and started" grep -q 'enable --now hq-update.timer' "$lib/systemctl.log"
expect "the binary is a root-owned plain file" test "$(stat -c '%u %a' /usr/local/bin/hq)" = "0 755"
expect "the trusted key is the one passed" cmp -s "$work/pub" /etc/hq/update.pub
expect "no update is left half done" test "$(jq -r '.in_progress' /var/lib/hq-update/state.json)" = null
if command -v systemd-analyze > /dev/null; then
    # A hosted image's own units complain about themselves too; only what names ours counts.
    systemd-analyze verify /etc/systemd/system/hq-update.service /etc/systemd/system/hq-update.timer 2>&1 | grep -E 'hq(-update)?\.(service|timer)' > "$work/analyze.out" || true
    expect "the installed unit files pass systemd-analyze verify" test ! -s "$work/analyze.out"
    [ ! -s "$work/analyze.out" ] || sed 's/^/        /' "$work/analyze.out" >&2
fi
# A short health wait keeps the failing cases quick.
printf 'health_tries = 3\nhealth_interval_secs = 1\n' > "$work/conf.add"
cat "$work/conf.add" /etc/hq/update.conf > "$work/conf.new" && install -m 644 "$work/conf.new" /etc/hq/update.conf

step "a signed update through the wrapper the unit runs"
publish 1.0.0-main.2
/usr/local/lib/hq/hq-updater > "$work/update2.out" 2>&1 || { tail -10 "$work/update2.out" >&2; fail "hq-updater failed"; }
expect "installed version is 1.0.0-main.2" test "$(installed_version)" = 1.0.0-main.2
expect "/health reports the new build" test "$(health_version)" = 1.0.0-main.2
expect "the previous binary is kept" test "$(/var/lib/hq-update/bin/hq.1 --version | awk '{print $2}')" = 1.0.0-main.1
expect "a database snapshot was taken" bash -c "ls /opt/hq/data/update-snapshots/vault-*.db > /dev/null 2>&1"

step "a download changed after signing is refused and nothing changes"
publish 1.0.0-main.3
# A well-formed archive holding a program that still runs and still reports the signed version, so
# only the size and checksum the signed manifest carries can tell it from the real one.
tampered="$work/tampered"
mkdir "$tampered"
tar -xzf "$root/v1.0.0-main.3/hq-1.0.0-main.3-linux-x86_64.tar.gz" -C "$tampered"
printf 'x' >> "$tampered/hq"
tar -czf "$root/v1.0.0-main.3/hq-1.0.0-main.3-linux-x86_64.tar.gz" -C "$tampered" hq
before=$(installed_hash)
expect_refused "hq-updater exits non-zero" /usr/local/lib/hq/hq-updater
expect "the refusal names the download, not something later" grep -qE "size limit|checksum|bytes" "$work/last.out"
expect "the installed program is untouched" test "$(installed_hash)" = "$before"
expect "still serving 1.0.0-main.2" test "$(health_version)" = 1.0.0-main.2
expect "no update is left half done" test "$(jq -r '.in_progress' /var/lib/hq-update/state.json)" = null

step "a release that installs but never gets healthy is rolled back and then skipped"
publish 1.0.0-main.4 broken
expect_refused "hq-updater exits non-zero" /usr/local/lib/hq/hq-updater
expect "the old program is back" test "$(installed_version)" = 1.0.0-main.2
expect "and healthy again" test "$(health_version)" = 1.0.0-main.2
expect "the bad version is recorded as blocked" bash -c "jq -e '.blocked | map(.version) | index(\"1.0.0-main.4\") != null' /var/lib/hq-update/state.json > /dev/null"
expect "the next timer tick leaves it alone" /usr/local/lib/hq/hq-updater
expect "still 1.0.0-main.2 after that tick" test "$(installed_version)" = 1.0.0-main.2

step "a manual rollback"
/usr/local/bin/hq update --rollback > "$work/rollback.out" 2>&1 || { tail -10 "$work/rollback.out" >&2; fail "rollback failed"; }
expect "back on 1.0.0-main.1" test "$(installed_version)" = 1.0.0-main.1
expect "and healthy" test "$(health_version)" = 1.0.0-main.1

step "running the installer again keeps its settings and leaves the program alone"
before=$(installed_hash)
conf_before=$(grep -E '^(repo|channel|base_url)' /etc/hq/update.conf | sort)
bash deploy/install.sh --repo "$repo" --pubkey "$work/pub" > "$work/rerun.out" 2>&1 || { tail -10 "$work/rerun.out" >&2; fail "re-run failed"; }
expect "the installed program is untouched" test "$(installed_hash)" = "$before"
expect "repo, channel and base_url are kept" test "$(grep -E '^(repo|channel|base_url)' /etc/hq/update.conf | sort)" = "$conf_before"

step "a symlinked /usr/local/bin/hq is refused by both root scripts"
cp /usr/local/bin/hq "$work/hq-elsewhere"
mv /usr/local/bin/hq "$work/hq-moved"
ln -s "$work/hq-elsewhere" /usr/local/bin/hq
expect_refused "the unit's wrapper will not run it as root" /usr/local/lib/hq/hq-updater
expect "and it is the wrapper's own check that said so, not only the updater's" grep -q 'hq-updater: refusing to run' "$work/last.out"
expect_refused "install.sh will not run it as root" bash deploy/install.sh --repo "$repo" --pubkey "$work/pub"
rm /usr/local/bin/hq
mv "$work/hq-moved" /usr/local/bin/hq

echo
if [ "$failures" -eq 0 ]; then
    echo "update-e2e: all cases passed"
else
    echo "update-e2e: $failures case(s) failed" >&2
    exit 1
fi
