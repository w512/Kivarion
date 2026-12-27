#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
./scripts/build-native.sh
for arch in arm64 x86_64; do
    swift build --package-path macos -c release --arch "$arch" --product Kivarion
done
sparkle=$(./scripts/sparkle-macos.sh)
# Assembled from scratch, so no signature, profile or ticket of an earlier build stays.
stage=$(mktemp -d target/package.XXXXXX)
trap 'rm -rf "$stage"' EXIT
bundle="$stage/Kivarion.app"
mkdir -p "$bundle/Contents/"{MacOS,Resources,Frameworks}
python3 scripts/licenses.py "$bundle/Contents/Resources/Licenses.json"
cp macos/Resources/Info.plist "$bundle/Contents/"
cp macos/Resources/Kivarion.icns "$bundle/Contents/Resources/"
xcrun lipo -create macos/.build/{arm64,x86_64}-apple-macosx/release/Kivarion -output "$bundle/Contents/MacOS/Kivarion"
ditto "$sparkle/Sparkle.framework" "$bundle/Contents/Frameworks/Sparkle.framework"
codesign --force --sign - "$bundle"
codesign --verify --deep --strict "$bundle"
output="target/Kivarion.app"
if [[ -e "$output" ]]; then mv "$output" "$stage/previous.app"; fi
mv "$bundle" "$output"
echo "$PWD/$output"
