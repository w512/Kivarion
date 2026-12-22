#!/bin/bash
# Packs the signed app into a disk image with a link to Applications.
#
#   SIGN_IDENTITY=… ./scripts/dmg-macos.sh target/Kivarion.dmg
set -euo pipefail
cd "$(dirname "$0")/.."
: "${SIGN_IDENTITY:?Set SIGN_IDENTITY}"
output="${1:?Name the disk image}"
bundle="target/Kivarion.app"
codesign --verify --deep --strict "$bundle"
stage=$(mktemp -d target/dmg.XXXXXX)
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/image"
ditto "$bundle" "$stage/image/Kivarion.app"
ln -s /Applications "$stage/image/Applications"
hdiutil create -quiet -volname "Kivarion" -fs HFS+ -format UDZO \
    -srcfolder "$stage/image" "$stage/image.dmg"
codesign --timestamp --sign "$SIGN_IDENTITY" "$stage/image.dmg"
codesign --verify --strict "$stage/image.dmg"
hdiutil verify -quiet "$stage/image.dmg"
mv -f "$stage/image.dmg" "$output"
echo "$output"
