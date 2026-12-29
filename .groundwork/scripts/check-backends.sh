#!/usr/bin/env bash
set -euo pipefail
if [[ -n "${GROUNDWORK_EVIDENCE_DIR:-}" ]]; then
  export PEAR_BACKEND_EVIDENCE="$GROUNDWORK_EVIDENCE_DIR"
fi
cargo build --locked -j3 -p pear-scheduler --lib
cargo test --locked -j3 -p pear-backend
