#!/usr/bin/env bash
# Install the pinned Rust toolchain for a CI job, and remove every other toolchain.
#
#   scripts/ci/install-rust.sh 1.98.1
#   scripts/ci/install-rust.sh 1.98.1 --component clippy
#   scripts/ci/install-rust.sh 1.98.1 --target x86_64-apple-darwin
#
# Anything after the version goes to `rustup toolchain install` (components, targets).
#
# Why the removal: Swatinem/rust-cache puts a hash of EVERY toolchain `rustup toolchain list` shows
# into its cache key. The hosted runner images ship their own `stable`, and GitHub bumps it every
# image update, so the key changed with each image and every Rust job started from an empty cache
# (macOS and Windows builds took 2 to 3 times as long, Release build legs 5 to 13 minutes longer).
# With only the pinned toolchain left, the key moves when this repo bumps RUST_TOOLCHAIN and at
# no other time. Nothing here builds with the image's toolchain, so nothing is lost.
set -euo pipefail

[ "$#" -ge 1 ] || { echo "usage: install-rust.sh <version> [rustup toolchain install args...]" >&2; exit 2; }
version=$1
shift

rustup toolchain install "$version" --profile minimal "$@"
rustup default "$version"

# `rustup toolchain list` prints names like `1.98.1-x86_64-unknown-linux-gnu (default)`.
# Failing to remove one only leaves the cache key unstable, so it warns instead of failing the job.
rustup toolchain list | awk '{ print $1 }' | while read -r toolchain; do
  case "$toolchain" in
    "$version" | "$version"-*) continue ;;
  esac
  echo "removing $toolchain so it stays out of the cache key"
  rustup toolchain uninstall "$toolchain" || echo "::warning::could not remove $toolchain; the Rust cache key may change with the runner image"
done

rustup toolchain list
rustc -vV
