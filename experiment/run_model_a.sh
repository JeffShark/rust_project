#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
source "$HERE/../../../env.sh"
for task in m1 m2; do
  for run in 1 2 3; do
    echo "===== model-a $task run-$run ====="
    CARGO_TARGET_DIR="$HERE/target/$task-run-$run" \
      cargo test --manifest-path "$HERE/model-a/$task/run-$run/Cargo.toml"
  done
done
