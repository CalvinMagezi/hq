#!/usr/bin/env bash
# Tests android-sign.sh with a stand-in for apksigner: what it is asked to do, and that the key is
# gone afterwards, also when signing fails. Needs no Android SDK and no real key.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "${tmp:?}"' EXIT
unset ANDROID_HOME ANDROID_SDK_ROOT ANDROID_KEYSTORE_B64 ANDROID_KEYSTORE_PASSWORD ANDROID_KEY_ALIAS
export SIGN_TMPFS="$tmp/shm" LOG="$tmp/log"
mkdir -p "$tmp/bin" "$tmp/in" "$SIGN_TMPFS"

# Records its arguments and the keystore it was given, then copies --in to --out.
cat > "$tmp/bin/apksigner" <<'FAKE'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >> "$LOG"
[ -z "${FAIL_SIGNING:-}" ] || exit 1
while [ $# -gt 0 ]; do
    case "$1" in
    --ks) printf 'keystore %s %s\n' "$(cat "$2")" "$(stat -c %a "$2")" >> "$LOG"; shift ;;
    --in) in=$2; shift ;;
    --out) out=$2; shift ;;
    esac
    shift
done
cp "$in" "$out"
FAKE
chmod +x "$tmp/bin/apksigner"
export PATH="$tmp/bin:$PATH"

fail() { echo "FAIL: $*" >&2; exit 1; }
sign() { bash "$here/android-sign.sh" "$@"; }
keys_left() { [ -n "$(ls -A "$SIGN_TMPFS")" ]; }

echo app > "$tmp/in/agent-hq-android-unsigned.apk"
echo home > "$tmp/in/agent-hq-home-android-unsigned.apk"

if sign --out "$tmp/out" "$tmp"/in/*.apk 2>/dev/null; then fail "signed without a key"; fi

ANDROID_KEYSTORE_B64=$(printf 'fake keystore' | base64)
export ANDROID_KEYSTORE_B64 ANDROID_KEYSTORE_PASSWORD=fake-password ANDROID_KEY_ALIAS=fake-alias

for name in ANDROID_KEYSTORE_B64 ANDROID_KEYSTORE_PASSWORD ANDROID_KEY_ALIAS; do
    if env "$name=" bash "$here/android-sign.sh" --out "$tmp/out" "$tmp"/in/*.apk 2>/dev/null; then
        fail "signed with an empty $name"
    fi
done
[ ! -e "$LOG" ] || fail "apksigner ran although a setting was missing"

sign --out "$tmp/out" "$tmp"/in/*.apk
[ "$(cat "$tmp/out/agent-hq-android.apk")" = app ] || fail "the app was not signed under its own name"
[ "$(cat "$tmp/out/agent-hq-home-android.apk")" = home ] || fail "the launcher was not signed under its own name"
[ "$(find "$tmp/out" -type f | wc -l)" -eq 2 ] || fail "unexpected files in the output"
[ "$(grep -c '^keystore fake keystore 600$' "$LOG")" -eq 2 ] || fail "the keystore was wrong or readable by others"
for scheme in v1 v2 v3; do
    [ "$(grep -c -- "--$scheme-signing-enabled true" "$LOG")" -eq 2 ] || fail "$scheme signing was not asked for"
done
grep -q -- '--ks-key-alias fake-alias' "$LOG" || fail "the key name was not passed"
if grep -q fake-password "$LOG"; then fail "the password was on the command line"; fi
if keys_left; then fail "the keystore was left behind"; fi

if FAIL_SIGNING=1 sign --out "$tmp/out2" "$tmp"/in/*.apk 2>/dev/null; then fail "a failed signing passed"; fi
if keys_left; then fail "the keystore was left behind after a failure"; fi
if sign --out "$tmp/out3" "$tmp/in/missing.apk" 2>/dev/null; then fail "signed a file that is not there"; fi

echo "android-sign-test: all cases passed"
