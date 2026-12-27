#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=13.0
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
# Panics name source files. The folders of whoever builds the app stay out of it.
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
sysroot="$("$RUSTC" --print sysroot)"
export RUSTFLAGS="--remap-path-prefix=$HOME=/home --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$sysroot=/rust --remap-path-prefix=$PWD=/kivarion"
export CFLAGS="-ffile-prefix-map=$HOME=/home"
"$cargo_bin" build --locked --release -p kivarion-desktop --target-dir target/desktop \
    --target "${archs[0]}" --target "${archs[1]}"
sparkle=$(./scripts/sparkle-macos.sh)
# Assembled from scratch, so no signature, profile or ticket of an earlier build stays.
stage=$(mktemp -d target/package.XXXXXX)
trap 'rm -rf "$stage"' EXIT
bundle="$stage/Kivarion.app"
mkdir -p "$bundle/Contents/"{MacOS,Resources,Frameworks}
python3 scripts/licenses.py "$bundle/Contents/Resources/Licenses.json"
cp macos/Resources/Info.plist "$bundle/Contents/"
cp macos/Resources/Kivarion.icns "$bundle/Contents/Resources/"
xcrun lipo -create target/desktop/{aarch64,x86_64}-apple-darwin/release/kivarion-desktop -output "$bundle/Contents/MacOS/Kivarion"
ditto "$sparkle/Sparkle.framework" "$bundle/Contents/Frameworks/Sparkle.framework"
codesign --force --sign - "$bundle"
codesign --verify --deep --strict "$bundle"
output="target/Kivarion.app"
if [[ -e "$output" ]]; then mv "$output" "$stage/previous.app"; fi
mv "$bundle" "$output"
echo "$PWD/$output"
