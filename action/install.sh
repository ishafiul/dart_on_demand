#!/usr/bin/env bash
# Puts dod from a release on the PATH of the steps that follow, after
# checking it against the release's SHA256SUMS.
set -euo pipefail

repo="https://github.com/ishafiul/dart_on_demand/releases"
case "$RUNNER_OS-$RUNNER_ARCH" in
  Linux-X64) platform=linux-x64 ;;
  Linux-ARM64) platform=linux-arm64 ;;
  macOS-X64) platform=macos-x64 ;;
  macOS-ARM64) platform=macos-arm64 ;;
  *) echo "::error::there's no dod for $RUNNER_OS $RUNNER_ARCH: use a Linux or macOS runner"; exit 1 ;;
esac
if [[ "$DOD_VERSION" == latest ]]; then from="$repo/latest/download"; else from="$repo/download/$DOD_VERSION"; fi

dir="$RUNNER_TEMP/dod"
file="dod-cli-$platform.tar.gz"
mkdir -p "$dir"
cd "$dir"
for f in "$file" SHA256SUMS; do
  curl -fsSL --retry 3 -O "$from/$f" || { echo "::error::can't download $from/$f"; exit 1; }
done
grep -E " \*?$file\$" SHA256SUMS > wanted || { echo "::error::$file isn't in the release's SHA256SUMS"; exit 1; }
if command -v sha256sum > /dev/null; then sha256sum -c wanted; else shasum -a 256 -c wanted; fi
tar -xzf "$file" dod
echo "$dir" >> "$GITHUB_PATH"
./dod --version
