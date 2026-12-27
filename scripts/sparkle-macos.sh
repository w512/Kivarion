#!/bin/bash
# Unpacks the pinned Sparkle release under target/ and prints its folder.
set -euo pipefail
cd "$(dirname "$0")/.."
version=2.11.0
sha=34940e60a4f8a0b1c3bcbb8a6ecc15a0708b55d0b667e9a3bfc732df354bb89e
root="target/sparkle-$version"
archive="$root.tar.xz"
mkdir -p target
if [[ ! -f "$archive" ]]; then
    part=$(mktemp target/sparkle-download.XXXXXX)
    trap 'rm -f "$part"' EXIT
    curl -fsSL --retry 3 -o "$part" \
        "https://github.com/sparkle-project/Sparkle/releases/download/$version/Sparkle-$version.tar.xz"
    echo "$sha  $part" | shasum -a 256 -c - >&2
    mv "$part" "$archive"
fi
echo "$sha  $archive" | shasum -a 256 -c - >&2
mkdir -p "$root"
tar -xf "$archive" -C "$root" ./Sparkle.framework ./bin ./LICENSE
# The notice shown in the app belongs to this very version.
cmp "$root/LICENSE" macos/Resources/Licenses/Sparkle.txt
printf '%s\n' "$root"
