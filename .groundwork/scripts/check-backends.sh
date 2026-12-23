#!/usr/bin/env bash
set -euo pipefail
if [[ -n "${GROUNDWORK_EVIDENCE_DIR:-}" ]]; then
  export PEAR_BACKEND_EVIDENCE="$GROUNDWORK_EVIDENCE_DIR"
fi
cargo test -p pear-backend
