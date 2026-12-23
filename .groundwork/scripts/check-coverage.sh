#!/usr/bin/env bash
set -euo pipefail

cd "${GROUNDWORK_SOURCE_DIR:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}"
for tool in node cargo rustc ar timeout; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "Coverage prerequisite missing: $tool" >&2
    exit 2
  fi
done

seconds=${PEAR_COVERAGE_TIMEOUT_SECONDS:-900}
if [[ ! "$seconds" =~ ^[1-9][0-9]{0,4}$ ]] || (( seconds > 86400 )); then
  echo "PEAR_COVERAGE_TIMEOUT_SECONDS must be between 1 and 86400." >&2
  exit 2
fi

# timeout controls the complete process group, including tests and spawned CLIs.
if timeout --signal=TERM --kill-after=10s "${seconds}s" \
  node .groundwork/scripts/coverage-report.mjs; then
  exit 0
else
  status=$?
  if (( status == 124 || status == 137 )); then
    echo "Coverage exceeded its ${seconds}s time limit." >&2
  fi
  exit "$status"
fi
