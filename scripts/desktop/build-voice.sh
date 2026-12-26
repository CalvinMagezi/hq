#!/usr/bin/env bash
# Builds hq-voice (apps/voice), the program that hears and speaks in a talk, and puts it into a
# built AgentHQ.app next to the app's own program. Run it before the app is signed.
#
# Usage: build-voice.sh <path/to/AgentHQ.app> [rust target]
set -euo pipefail

app=${1:?usage: build-voice.sh AgentHQ.app [target]}
target=${2:-}
[[ $(uname -s) == Darwin ]] || { echo 'build-voice.sh runs on macOS only' >&2; exit 1; }
[[ -d $app/Contents/MacOS ]] || { echo "not an app bundle: $app" >&2; exit 1; }
app=$(cd "$app" && pwd)

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
case ${target:-$(uname -m)} in
  aarch64-apple-darwin | arm64) platform=osx-arm64 ;;
  x86_64-apple-darwin | x86_64) platform=osx-x64 ;;
  *) echo "hq-voice is not built for $target" >&2; exit 1 ;;
esac
SHERPA_ONNX_ARCHIVE_DIR=$("$root/scripts/desktop/fetch-voice-lib.sh" "$platform" "$root/apps/voice/libs")
export SHERPA_ONNX_ARCHIVE_DIR
# As the app itself (tauri.conf.json, minimumSystemVersion).
export MACOSX_DEPLOYMENT_TARGET=12.0

cd "$root/apps/voice"
if [[ -n $target ]]; then
  cargo build --release --locked --target "$target"
  built=target/$target/release/hq-voice
else
  cargo build --release --locked
  built=target/release/hq-voice
fi
install -m 755 "$built" "$app/Contents/MacOS/hq-voice"
echo "hq-voice is in $app"
