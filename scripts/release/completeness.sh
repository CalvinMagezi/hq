#!/usr/bin/env bash
# What a main-channel release does not carry, one plain line per missing piece:
#   completeness.sh --version V [--without-mac] < asset names, one per line
# --without-mac is for the Release run, which the Mac builds follow (release-mac.yml).
# Prints nothing for a complete release. A release can go out without some pieces (GitHub gives a
# Mac job no runner, a download is refused), and nothing else says so to the person reading it.
set -euo pipefail

version="" mac=1
while [ $# -gt 0 ]; do
    if [ "$1" = --without-mac ]; then mac=0; shift; continue; fi
    [ $# -ge 2 ] || { echo "completeness.sh: missing value for $1" >&2; exit 2; }
    case "$1" in
        --version) version=$2 ;;
        *) echo "completeness.sh: unknown argument $1" >&2; exit 2 ;;
    esac
    shift 2
done
[[ "$version" =~ ^[0-9A-Za-z._-]+$ ]] || { echo "usage: completeness.sh --version V < asset-names" >&2; exit 2; }

assets=$(cat)
has() { grep -Fxq -- "$1" <<< "$assets"; }
# label, then every asset the piece needs
need() {
    local label=$1 asset
    shift
    for asset in "$@"; do
        has "$asset" || { echo "$label"; return; }
    done
}

if [ "$mac" -eq 1 ]; then
    need "Mac app for Apple Silicon" "hq-desktop-$version-darwin-aarch64.tar.gz" desktop-channel.json desktop-channel.json.minisig
    need "Mac app for Intel" "hq-desktop-$version-darwin-x86_64.tar.gz" desktop-channel-x86_64.json desktop-channel-x86_64.json.minisig
    need "hq for Apple Silicon Macs" "hq-$version-darwin-aarch64.tar.gz" manifest-darwin-aarch64.json manifest-darwin-aarch64.json.minisig
    need "hq for Intel Macs" "hq-$version-darwin-x86_64.tar.gz" manifest-darwin-x86_64.json manifest-darwin-x86_64.json.minisig
fi
need "Android apps" agent-hq-android.apk agent-hq-home-android.apk agent-hq-keys-android.apk agent-hq-engine-android.apk android-channel.json android-channel.json.minisig
