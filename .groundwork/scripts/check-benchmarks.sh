#!/usr/bin/env bash
set -euo pipefail
evidence="${GROUNDWORK_EVIDENCE_DIR:-.groundwork/tmp/benchmark-evidence}"
mkdir -p "$evidence"
mkdir -p .groundwork/tmp/benchmark-tool-temp
export TMPDIR="$PWD/.groundwork/tmp/benchmark-tool-temp"
cargo build -p pear-cli --bin pear --example pear-bench 2>&1 | tee "$evidence/build.log"
cargo run --quiet -p pear-cli --example pear-bench -- --samples 5 --output "$evidence" 2>&1 | tee "$evidence/benchmark.log"
regex_bench() {
  "${PEAR_CLANG:-clang-20}" -std=c11 -O3 -pthread "$@" benchmarks/regex.c -o "$TMPDIR/regex-bench" \
    -lcurl -lcrypto -lm 2>&1 | tee -a "$evidence/build.log" || return 1
  "$TMPDIR/regex-bench"
}
regex_bench | tee "$evidence/regex.log"
regex_bench -DPEAR_REGEX_SCALAR | tee -a "$evidence/regex.log"
