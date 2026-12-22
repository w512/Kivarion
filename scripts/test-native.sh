#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
shasum -a 256 -c fixtures/SHA256SUMS
shasum -a 256 -c fixtures/SwiftPaired.sha256
shasum -a 256 -c fixtures/SwiftKeyOnly.sha256
shasum -a 256 -c fixtures/SwiftLarge.sha256
./scripts/build-native.sh
cd macos
xcodebuild test -scheme KivarionNative-Package -destination "platform=macOS,arch=$(uname -m)" \
    -derivedDataPath "$PWD/../target/Xcode" CODE_SIGNING_ALLOWED=NO
