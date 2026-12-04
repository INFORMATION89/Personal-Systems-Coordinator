#!/usr/bin/env bash
# Build a standalone Swift package from the pinned Rust workspace.
set -euo pipefail

if [[ $# -ne 1 ]]; then
    echo "Usage: $0 <new-output-directory>" >&2
    exit 2
fi
if [[ "$(uname -s)" != Darwin ]]; then
    echo "XCFramework packaging requires macOS and Xcode." >&2
    exit 1
fi
xcodebuild -version >/dev/null
repo="$(cd "$(dirname "$0")/../.." && pwd)"
output="$1"
mkdir "$output"
output="$(cd "$output" && pwd)"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
export MACOSX_DEPLOYMENT_TARGET=13.0
cd "$repo"

cargo build --locked -p psc-ffi --release --features bindgen --target-dir "$scratch/build"
"$scratch/build/release/psc-bindgen" generate --library "$scratch/build/release/libpsc_ffi.dylib" \
    --language swift --no-format --out-dir "$scratch/generated"
for target in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --locked -p psc-ffi --release --lib --target "$target" --target-dir "$scratch/build"
done
lipo -create \
    "$scratch/build/aarch64-apple-darwin/release/libpsc_ffi.a" \
    "$scratch/build/x86_64-apple-darwin/release/libpsc_ffi.a" \
    -output "$scratch/libpsc_ffi.a"
architectures="$(lipo -archs "$scratch/libpsc_ffi.a" | tr ' ' '\n' | LC_ALL=C sort)"
if [[ "$architectures" != $'arm64\nx86_64' ]]; then
    echo "The macOS archive does not contain exactly arm64 and x86_64." >&2
    exit 1
fi
mkdir "$scratch/headers"
cp "$scratch/generated/psc_ffiFFI.h" "$scratch/headers"
cp "$scratch/generated/psc_ffiFFI.modulemap" "$scratch/headers/module.modulemap"
xcodebuild -create-xcframework -library "$scratch/libpsc_ffi.a" -headers "$scratch/headers" \
    -output "$output/psc_ffiFFI.xcframework"
cp bindings/macos/Package.swift "$output/"
cp -R bindings/macos/Sources bindings/macos/Tests "$output/"
cp "$scratch/generated/psc_ffi.swift" "$output/Sources/PSC/"
cp LICENSE NOTICE "$output/"
