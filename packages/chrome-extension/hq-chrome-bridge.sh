#!/bin/sh
# Native Messaging host entrypoint for Chrome.
# Chrome requires "path" in online.agenthq.browser.json to be an executable with no args.
set -eu
HQ_BIN="${HQ_BIN:-$HOME/bin/hq}"
exec "$HQ_BIN" chrome-bridge "$@"
