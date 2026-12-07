#!/usr/bin/env bash
# Compare against the target branch during the temporary S0–S6 warning rollout.
set -euo pipefail
cd "$(dirname "$0")/.."

integration=82da9fa9aca6e60905cfa3ed994b377fee119eee
reference="${1:-$integration}"
if ! git cat-file -e "$reference^{commit}" 2>/dev/null; then
  git fetch --no-tags --depth=1 origin "$reference"
fi
# Pre-integration commits have different lint settings.
if ! git cat-file -e "$reference:ci/clippy_ratchet.sh" 2>/dev/null; then
  reference="$integration"
  if ! git cat-file -e "$reference^{commit}" 2>/dev/null; then
    git fetch --no-tags --depth=1 origin "$reference"
  fi
fi

scratch="$(mktemp -d)"
cleanup() {
  rm -rf -- "$scratch"
}
trap cleanup EXIT

# Keep each tree's Rust artifacts separate so diagnostic locations cannot be cached across trees.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
mkdir "$scratch/reference"
git archive "$reference" | tar -x -C "$scratch/reference"

check() (
  cd "$1"
  if ! cargo clippy --workspace --all-targets --all-features --locked \
    --message-format=json >"$2"; then
    python3 -c 'import json, sys
for line in sys.stdin:
    item = json.loads(line)
    if item.get("reason") == "compiler-message":
        sys.stderr.write(item["message"].get("rendered") or "")' <"$2"
    exit 1
  fi
)
CARGO_TARGET_DIR="$scratch/reference-target" check "$scratch/reference" "$scratch/reference.json"
check "$PWD" "$scratch/current.json"
python3 ci/clippy_ratchet.py "$scratch/reference" "$scratch/reference.json" "$scratch/current.json"
