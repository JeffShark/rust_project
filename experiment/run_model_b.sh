#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
source "$HERE/../../../env.sh"
ROOT="$(cd "$HERE/../../.." && pwd)"
TARGET_BASE="$ROOT/../rust_target/exp-b"
for task in m1 m2; do
  for run in 1 2 3; do
    echo "===== model-b $task run-$run ====="
    CARGO_TARGET_DIR="$TARGET_BASE/$task-run-$run" \
      cargo test --manifest-path "$HERE/model-b/$task/run-$run/Cargo.toml"
  done
done
echo "===== model-b m1 run-3-fixed ====="
CARGO_TARGET_DIR="$TARGET_BASE/m1-run-3-fixed" \
  cargo test --manifest-path "$HERE/model-b/m1/run-3-fixed/Cargo.toml"
