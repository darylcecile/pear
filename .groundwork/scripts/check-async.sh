#!/usr/bin/env bash
# Usage: check-async.sh progress|memory|server|existing [--smoke] [--control]
set -euo pipefail
mkdir -p .groundwork/tmp/benchmark-tool-temp
export TMPDIR="$PWD/.groundwork/tmp/benchmark-tool-temp"
if [[ -z ${PEAR_BIN:-} ]]; then
  # A failed build gives no observation, so the result is inconclusive.
  cargo build --release --locked -p pear-cli -p pear-scheduler || exit 2
  export PEAR_BIN="${CARGO_TARGET_DIR:-target}/release/pear"
fi
exec python3 -B benchmarks/async/measure.py "$@"
