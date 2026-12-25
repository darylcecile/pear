#!/usr/bin/env bash
set -euo pipefail
root=$(pwd)
cache="$root/.groundwork/cache/runtime-check-$$"
mkdir -p "$cache/.groundwork/cache/runtime" "$cache/compiler-scratch"
export TMPDIR="$cache/compiler-scratch"
save_evidence() {
  local code=$?
  if [ -n "${GROUNDWORK_EVIDENCE_DIR:-}" ]; then
    for name in build.log sanitizer.log tsan.log tests.log abi.log gcov.log coverage.json report.txt pear_runtime.gcov.json.gz; do
      if [ -f "$cache/$name" ]; then cp "$cache/$name" "$GROUNDWORK_EVIDENCE_DIR/"; fi
    done
  fi
  if [ "$code" -ne 0 ]; then
    for name in build.log sanitizer.log tsan.log tests.log; do
      if [ -f "$cache/$name" ]; then tail -40 "$cache/$name" >&2; fi
    done
  fi
}
trap save_evidence EXIT
cc=${PEAR_RUNTIME_CC:-gcc}
common=(-std=c11 -O0 -g -Wall -Wextra -Werror -pthread)
libraries=(-lcurl -lcrypto -lm -pthread -ldl)
run_build() {
  printf 'command:' >> "$cache/build.log"
  printf ' %q' "$@" >> "$cache/build.log"
  printf '\n' >> "$cache/build.log"
  local status=0
  "$@" >> "$cache/build.log" 2>&1 || status=$?
  printf 'exit status: %s\n' "$status" >> "$cache/build.log"
  return "$status"
}
run_build "$cc" --version
run_build "$cc" "${common[@]}" -shared -fPIC "$root/runtime/tests/native_adapter.c" -o "$cache/adapter.so"
run_build "$cc" "${common[@]}" -fsanitize=address,undefined -fno-omit-frame-pointer \
  "$root/runtime/tests/runtime_test.c" -o "$cache/sanitized" "${libraries[@]}"
nm -g --defined-only "$cache/sanitized" > "$cache/symbols.txt"
node -e '
const fs = require("node:fs");
const header = fs.readFileSync(process.argv[1], "utf8");
const symbols = fs.readFileSync(process.argv[2], "utf8").split("\n");
const names = [...new Set([...header.matchAll(/\b(pear_[A-Za-z_]+)\s*\(/g)].map(match => match[1]))];
const missing = names.filter(name => !symbols.some(line => line.endsWith(" " + name)));
console.log(`${names.length} declared ABI functions checked; missing: ${missing.join(", ") || "none"}`);
if (missing.length) process.exit(1);
' "$root/runtime/pear_runtime.h" "$cache/symbols.txt" > "$cache/abi.log"
(
  cd "$cache"
  ASAN_OPTIONS=detect_leaks=1 LSAN_OPTIONS="suppressions=$root/runtime/tests/lsan.supp" \
    ./sanitized --adapter "$cache/adapter.so" > sanitizer.log 2>&1
)
run_build "$cc" "${common[@]}" -fsanitize=thread "$root/runtime/tests/runtime_test.c" \
    -o "$cache/thread-sanitized" "${libraries[@]}"
(cd "$cache" && ./thread-sanitized --adapter "$cache/adapter.so" > tsan.log 2>&1)
run_build "$cc" "${common[@]}" --coverage "$root/runtime/tests/runtime_test.c" \
  -o "$cache/coverage" "${libraries[@]}"
(
  cd "$cache"
  ./coverage --adapter "$cache/adapter.so" > tests.log 2>&1
  gcov -b -c -j -o coverage-runtime_test.gcno "$root/runtime/pear_runtime.c" > gcov.log
)
node "$root/.groundwork/scripts/runtime-coverage.mjs" "$root" "$cache/pear_runtime.gcov.json.gz" "$cache/coverage.json" | tee "$cache/report.txt"
cat "$cache/tests.log" "$cache/sanitizer.log" "$cache/tsan.log"
printf 'Runtime evidence: %s\n' "$cache"
