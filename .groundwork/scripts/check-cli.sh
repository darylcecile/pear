#!/usr/bin/env bash
set -euo pipefail
evidence="${GROUNDWORK_EVIDENCE_DIR:-.groundwork/tmp/cli-evidence}"
mkdir -p "$evidence"
mkdir -p .groundwork/tmp/cli-tool-temp
export TMPDIR="$PWD/.groundwork/tmp/cli-tool-temp"
export GROUNDWORK_EVIDENCE_DIR="$evidence"
cargo build --locked -j3 -p pear-cli --bin pear --example pear-bench -p pear-scheduler --lib 2>&1 | tee "$evidence/cli-build.log"
cargo test --locked -j3 -p pear-cli --test cli --test macros --test acceptance --test recording --no-fail-fast -- --nocapture 2>&1 | tee "$evidence/cli-tests.log"
