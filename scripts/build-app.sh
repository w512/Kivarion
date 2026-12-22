#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
./scripts/build-native.sh
for arch in arm64 x86_64; do
    swift build --package-path macos -c release --arch "$arch" --product Kivarion
done
bundle="target/Kivarion Native.app"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
cp macos/Resources/Info.plist "$bundle/Contents/"
cp macos/Resources/Kivarion.icns "$bundle/Contents/Resources/"
xcrun lipo -create macos/.build/{arm64,x86_64}-apple-macosx/release/Kivarion -output "$bundle/Contents/MacOS/Kivarion"
codesign --force --sign - "$bundle"
codesign --verify --strict "$bundle"
echo "$PWD/$bundle"
