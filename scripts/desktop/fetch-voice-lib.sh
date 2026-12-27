#!/usr/bin/env bash
# Downloads the speech library hq-voice links (apps/voice), checks and unpacks it, so its build
# fetches nothing by itself. Prints the folder of the libraries, for SHERPA_ONNX_LIB_DIR.
#
# The library's own build script can unpack too, but into target/, next to the profiles. A build
# cache (CI's) keeps only the profiles, so the next build finds "already unpacked" and no library.
#
# Usage: fetch-voice-lib.sh <linux-x64|osx-arm64|osx-x64> <folder>
set -euo pipefail

platform=${1:?usage: fetch-voice-lib.sh linux-x64|osx-arm64|osx-x64 folder}
dir=${2:?usage: fetch-voice-lib.sh linux-x64|osx-arm64|osx-x64 folder}

# The version pinned in apps/voice/Cargo.toml. A new version needs new sums.
readonly VERSION=2.0.4
case $platform in
  linux-x64) sum=26b2dcc7d07885bf3d0662c656bd6f8bdd24f83dad024fead68b1571aba052ed ;;
  osx-arm64) sum=9ad41dac6b0dec78a6750a494eb596c9eadce91e0f232bfe1b361b1ced7cd25e ;;
  osx-x64) sum=70a47de34c8a1708d80720940b3f197fefef690fd6837e1cbb1772527041a9a2 ;;
  *) echo "no speech library for $platform" >&2; exit 2 ;;
esac

stem="sherpa-onnx-v$VERSION-$platform-static-lib"
name="$stem.tar.bz2"
mkdir -p "$dir"
dir=$(cd "$dir" && pwd)
if command -v sha256sum >/dev/null; then sha=(sha256sum); else sha=(shasum -a 256); fi
matches() { [[ -f $1 && $("${sha[@]}" "$1" | cut -d' ' -f1) == "$sum" ]]; }

if ! matches "$dir/$name"; then
  curl --fail --silent --show-error --location --retry 4 --retry-delay 5 \
    --output "$dir/$name.part" \
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/v$VERSION/$name"
  if ! matches "$dir/$name.part"; then
    rm -f "$dir/$name.part"
    echo "$name is not the file that was expected" >&2
    exit 1
  fi
  mv "$dir/$name.part" "$dir/$name"
  rm -rf "${dir:?}/$stem"
fi
if [[ ! -d $dir/$stem/lib ]]; then
  # Into a folder of its own first, so an unpacking that breaks off is not taken for a whole one.
  rm -rf "$dir/unpacking"
  mkdir "$dir/unpacking"
  tar -xjf "$dir/$name" -C "$dir/unpacking"
  mv "$dir/unpacking/$stem" "$dir/$stem"
  rmdir "$dir/unpacking"
fi
echo "$dir/$stem/lib"
