#!/usr/bin/env bash
# Generate Kotlin bindings and both supported Android ABI libraries.
set -euo pipefail

if [[ $# -ne 1 ]]; then
    echo "Usage: $0 <new-output-directory>" >&2
    exit 2
fi

sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-${sdk:+$sdk/ndk/28.2.13676358}}"
if [[ ! -d "$ANDROID_NDK_HOME/toolchains/llvm" ]]; then
    echo "Install Android NDK 28.2.13676358 or set ANDROID_NDK_HOME." >&2
    exit 1
fi

repo="$(cd "$(dirname "$0")/../.." && pwd)"
mkdir "$1"
output="$(cd "$1" && pwd)"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT

case "$(uname -s)" in
    Darwin) extension=dylib ;;
    Linux) extension=so ;;
    *) echo "Run native generation on Linux or macOS." >&2; exit 1 ;;
esac

cd "$repo"
cargo build --locked -p psc-ffi --features bindgen --target-dir "$scratch/host"
"$scratch/host/debug/psc-bindgen" generate --library "$scratch/host/debug/libpsc_ffi.$extension" \
    --language kotlin --no-format --out-dir "$output/kotlin"
cargo ndk -t arm64-v8a -t x86_64 --platform 26 -o "$output/jniLibs" \
    build --locked --release -p psc-ffi --lib --target-dir "$scratch/android"

for abi in arm64-v8a x86_64; do
    test -s "$output/jniLibs/$abi/libpsc_ffi.so"
done
