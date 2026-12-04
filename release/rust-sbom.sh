#!/usr/bin/env bash
# Generate target-specific CycloneDX inventories from a committed PSC revision.
set -euo pipefail

if [[ $# -lt 2 || $# -gt 3 ]]; then
    echo "Usage: $0 <revision> <new-output-directory> [macos|android]" >&2
    exit 2
fi
case "${3:-all}" in
    macos) targets=(aarch64-apple-darwin x86_64-apple-darwin) ;;
    android) targets=(aarch64-linux-android x86_64-linux-android) ;;
    all) targets=(aarch64-apple-darwin x86_64-apple-darwin aarch64-linux-android x86_64-linux-android) ;;
    *) echo "Choose macos or android as the SBOM platform." >&2; exit 2 ;;
esac
repo="$(cd "$(dirname "$0")/.." && pwd)"
revision="$(git -C "$repo" rev-parse --verify "$1^{commit}")"
if [[ -e "$2" ]]; then
    echo "Choose a new SBOM output directory." >&2
    exit 1
fi
mkdir "$2"
output="$(cd "$2" && pwd)"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
git -C "$repo" archive "$revision" Cargo.toml Cargo.lock rust-toolchain.toml crates |
    tar -xf - -C "$scratch"
cd "$scratch"
cp Cargo.lock expected.lock
export CARGO_NET_OFFLINE=true
export SOURCE_DATE_EPOCH="$(git -C "$repo" show -s --format=%ct "$revision")"

for target in "${targets[@]}"; do
    cargo cyclonedx --manifest-path crates/psc-ffi/Cargo.toml --format json \
        --spec-version 1.6 --no-build-deps --target "$target" --target-in-filename
done
cmp expected.lock Cargo.lock
for target in "${targets[@]}"; do
    report="psc-ffi_$target.cdx.json"
    test -s "crates/psc-ffi/$report"
    python3 - "crates/psc-ffi/$report" "$output/$report" "$revision" <<'PY'
from pathlib import Path
import sys

source, destination, revision = sys.argv[1:]
build_path = "path+" + Path.cwd().as_uri() + "/"
report = Path(source).read_text(encoding="utf-8")
report = report.replace(build_path, "psc-source:" + revision + "/")
if "path+file://" in report:
    raise SystemExit("An absolute source path remains in the inventory.")
Path(destination).write_text(report, encoding="utf-8")
PY
done
printf '%s\n' "$revision" > "$output/psc-source-revision.txt"
