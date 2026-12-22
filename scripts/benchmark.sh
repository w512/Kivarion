#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
shasum -a 256 -c fixtures/SwiftLarge.sha256
if [[ ! -e target/benchmark-input.kdbx ]]; then
    cargo run --locked --release -p kivarion-compat -- fixtures/SwiftLarge.kdbx target/benchmark-input.kdbx copy
fi
./scripts/build-native.sh
./scripts/prepare-legacy.sh
python3 tools/benchmark/prepare.py
bash tools/benchmark/native.sh
python3 tools/benchmark/run.py
shasum -a 256 -c fixtures/SwiftLarge.sha256
