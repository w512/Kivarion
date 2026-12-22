#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=13.0
export CARGO_TARGET_DIR="$PWD/target"
# Use the same compiler for both targets even when Homebrew precedes rustup.
toolchain="${KIVARION_TOOLCHAIN:-stable}"
export RUSTC="$(rustup which --toolchain "$toolchain" rustc)"
cargo_bin="$(rustup which --toolchain "$toolchain" cargo)"
archs=(aarch64-apple-darwin x86_64-apple-darwin)
for arch in "${archs[@]}"; do
    if [[ ! -d "$("$RUSTC" --target "$arch" --print target-libdir)" ]]; then
        echo "Missing Rust target. Run rustup target add --toolchain $toolchain $arch" >&2
        exit 1
    fi
done
"$cargo_bin" build --locked --release -p kivarion-ffi --target "${archs[0]}" --target "${archs[1]}"
"$cargo_bin" build --locked -p kivarion-bindgen
stage="$(mktemp -d "$PWD/target/native.XXXXXXXX")"
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/headers"
for arch in "${archs[@]}"; do
    lib="target/$arch/release/libkivarion_ffi.a"
    target/debug/kivarion-bindgen generate --library "$lib" --language swift \
        --out-dir "$stage/$arch" --metadata-no-deps --no-format
done
diff -rq "$stage/${archs[0]}" "$stage/${archs[1]}"
src="$stage/${archs[0]}"
cp "$src/kivarion_ffiFFI.h" "$stage/headers/"
cp "$src/kivarion_ffiFFI.modulemap" "$stage/headers/module.modulemap"
xcrun lipo -create target/{aarch64,x86_64}-apple-darwin/release/libkivarion_ffi.a -output "$stage/libkivarion_ffiFFI.a"
xcrun lipo "$stage/libkivarion_ffiFFI.a" -verify_arch arm64 x86_64
xcodebuild -create-xcframework -library "$stage/libkivarion_ffiFFI.a" -headers "$stage/headers" \
    -output "$stage/kivarion_ffiFFI.xcframework"
mkdir -p macos/Generated macos/Sources/KivarionNative/Generated
cp -R "$stage/kivarion_ffiFFI.xcframework" macos/Generated/
cp "$src/kivarion_ffi.swift" macos/Sources/KivarionNative/Generated/
