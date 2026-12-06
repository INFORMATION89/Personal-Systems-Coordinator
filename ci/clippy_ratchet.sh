#!/usr/bin/env bash
# Warning ratchet: fail if the workspace has more clippy warnings than ci/clippy-baseline.txt.
# Lower the baseline in the same change that removes warnings. Never raise it.
set -euo pipefail
cd "$(dirname "$0")/.."
baseline="$(tr -d '[:space:]' < ci/clippy-baseline.txt)"
output="$(mktemp)"
trap 'rm -f "$output"' EXIT
# Real errors (for example a denied lint) fail here, before any counting.
cargo clippy --workspace --all-targets --all-features --locked --color never 2>"$output" || { cat "$output"; exit 1; }
# One "warning:" line per diagnostic; skip cargo's per-crate "generated N warnings" summaries.
count="$(grep -E '^warning' "$output" | grep -vcE 'generated [0-9]+ warnings?' || true)"
echo "clippy warnings: $count (baseline: $baseline)"
if (( count > baseline )); then
  echo "Warning count rose above the baseline. Fix the new warnings." >&2
  exit 1
fi
if (( count < baseline )); then
  echo "Count is below the baseline. Lower ci/clippy-baseline.txt to $count." >&2
fi
