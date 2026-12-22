#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p runs
dir="$(mktemp -d "$PWD/runs/native.XXXXXXXX")"
export NATIVE_TEST_COPY="$dir/edited.kdbx"
export NATIVE_TEST_NEW="$dir/new.kdbx"
export NATIVE_TEST_AUTOSAVE="$dir/autosaved.kdbx"
export NATIVE_TEST_RECOVERY="$dir/recovery.kdbx"
export NATIVE_TEST_FEATURES="$dir/features.kdbx"
swift test --package-path macos --filter "EditingTests|AutosaveTests|ProtectionTests/testAutoLock|EntryFeatureTests/testCardHistory"
bun scripts/check-copies.js
shasum -a 256 -c fixtures/SHA256SUMS
