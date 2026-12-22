#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
work="$PWD/target/benchmark-native"
mkdir -p "$work"
cp -R vendor/keepass "$work/"
sed -i '' '/let key = argon2::hash_raw/i\
        let t=std::time::Instant::now();
 /let key = argon2::hash_raw/a\
        println!("KDF {}",t.elapsed().as_secs_f64()*1000.);
' "$work/keepass/src/crypt/kdf.rs"
export MACOSX_DEPLOYMENT_TARGET=13.0
cargo build --config "patch.crates-io.keepass.path='$work/keepass'" --locked --release -p kivarion-ffi --target "$(uname -m | sed 's/arm64/aarch64/')-apple-darwin" --target-dir "$work/build"
swiftc -target "$(uname -m)-apple-macosx13.0" -parse-as-library -O -whole-module-optimization -I macos/Generated/*/*/Headers macos/Sources/KivarionNative/{*,Generated/*}.swift tools/benchmark/native.swift "$work"/build/*-apple-darwin/release/libkivarion_ffi.a -o "$work/Native"
