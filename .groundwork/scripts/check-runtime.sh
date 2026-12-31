#!/usr/bin/env bash
set -euo pipefail
root=$(pwd)
cache="$root/.groundwork/cache/runtime-check-$(node -p 'require("node:crypto").randomUUID()')"
mkdir -p "$cache/.groundwork/cache/runtime" "$cache/compiler-scratch"
export TMPDIR="$cache/compiler-scratch"
save_evidence() {
  local code=$?
  if [ -n "${GROUNDWORK_EVIDENCE_DIR:-}" ]; then
    for name in build.log sanitizer.log tsan.log tests.log abi.log gcov.log coverage.json report.txt pear_runtime.gcov.json.gz pear_runtime.c.gcov; do
      if [ -f "$cache/$name" ]; then cp "$cache/$name" "$GROUNDWORK_EVIDENCE_DIR/"; fi
    done
  fi
  if [ "$code" -ne 0 ]; then
    for name in build.log sanitizer.log tsan.log tests.log gcov.log; do
      if [ -f "$cache/$name" ]; then tail -40 "$cache/$name" >&2; fi
    done
  fi
}
trap save_evidence EXIT

common=(-std=c11 -O0 -g -Wall -Wextra -Werror -pthread)
libraries=(-lcurl -lcrypto -lm -pthread)
target=${CARGO_TARGET_DIR:-target}
case "$target" in
  /*) ;;
  *) target="$root/$target" ;;
esac
host="$target/debug"
case "$(uname -s)" in
  Darwin)
    cc=${PEAR_RUNTIME_CC:-$(brew --prefix llvm)/bin/clang}
    version=$("$cc" --version)
    if [[ $version == Apple* || ! $version =~ clang\ version\ ([0-9]+) ]] || (( BASH_REMATCH[1] < 23 )); then
      echo "The macOS runtime check needs Homebrew LLVM 23 or newer." >&2
      exit 2
    fi
    openssl=$(brew --prefix openssl@3)
    common+=(-isystem "$openssl/include")
    libraries+=(-L"$openssl/lib")
    gcov=("$(dirname "$(command -v "$cc")")/llvm-cov" gcov -b -c --intermediate-format)
    coverage_input=pear_runtime.c.gcov
    library=libpear_ui_host.dylib
    library_path="DYLD_LIBRARY_PATH=$host${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}"
    nm_flags=(-gU)
    leak_suppressions=lsan-macos.supp
    ;;
  Linux)
    cc=${PEAR_RUNTIME_CC:-gcc}
    libraries+=(-ldl)
    gcov=(gcov -b -c -j)
    coverage_input=pear_runtime.gcov.json.gz
    library=libpear_ui_host.so
    library_path="LD_LIBRARY_PATH=$host${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    nm_flags=(-g --defined-only)
    leak_suppressions=lsan.supp
    ;;
  *) echo "The native runtime check needs Linux or macOS." >&2; exit 2 ;;
esac
timeout=timeout
if ! command -v "$timeout" >/dev/null; then timeout=gtimeout; fi
if ! command -v "$timeout" >/dev/null; then
  echo "The native runtime check needs GNU timeout (timeout or gtimeout)." >&2
  exit 2
fi

run_build() {
  printf 'command:' >> "$cache/build.log"
  printf ' %q' "$@" >> "$cache/build.log"
  printf '\n' >> "$cache/build.log"
  local status=0
  "$@" >> "$cache/build.log" 2>&1 || status=$?
  printf 'exit status: %s\n' "$status" >> "$cache/build.log"
  return "$status"
}
run_build cargo build --locked -j3 -p pear-ui-host -p pear-scheduler
build_tests() {
  local binary=$1
  shift
  local compiler=$cc scheduler="$host/libpear_scheduler.a"
  if [[ $binary == thread-sanitized && -n ${PEAR_TSAN_CLANG:-} ]]; then
    # TSan needs to see the Rust scheduler's synchronization as well as C accesses.
    local triple
    triple=$(rustc -vV | sed -n 's/^host: //p')
    run_build env RUSTFLAGS="-Zsanitizer=thread -Zexternal-clangrt" \
      cargo build --locked -Zbuild-std --target "$triple" --target-dir "$cache/tsan" -p pear-scheduler
    compiler=$PEAR_TSAN_CLANG
    scheduler="$cache/tsan/$triple/debug/libpear_scheduler.a"
  fi
  run_build "$compiler" "${common[@]}" -DPEAR_UI -DPEAR_UI_RUNTIME_TEST -DPEAR_ASYNC "$@" \
    "$root/runtime/tests/runtime_test.c" "$root/runtime/ui/tests/ownership.c" \
    -o "$cache/$binary" "$host/$library" "$scheduler" -Wl,-rpath,"$host" "${libraries[@]}"
}
run_tests() (
  cd "$cache"
  local binary=$1 log=$2
  env "$library_path" PEAR_WORKERS=1 "$timeout" --kill-after=5s 180s "./$binary" --adapter "$cache/adapter.so" > "$log" 2>&1
)

run_build "$cc" --version
run_build "$cc" "${common[@]}" -shared -fPIC "$root/runtime/tests/native_adapter.c" -o "$cache/adapter.so"
run_build "$cc" "${common[@]}" "$root/runtime/tests/runtime_test.c" -o "$cache/synchronous" "${libraries[@]}"
(cd "$cache" && "$timeout" --kill-after=5s 180s ./synchronous --tasks >> build.log 2>&1)
build_tests sanitized -fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer
nm "${nm_flags[@]}" "$cache/sanitized" > "$cache/symbols.txt"
node -e '
const fs = require("node:fs");
const [symbolFile, scalarFile, ...headers] = process.argv.slice(1);
const header = headers.map(path => fs.readFileSync(path, "utf8")).join("\n");
const scalar = fs.readFileSync(scalarFile, "utf8");
const symbols = new Set(fs.readFileSync(symbolFile, "utf8").trim().split("\n")
  .map(line => line.trim().split(/\s+/).pop().replace(/^_/, "")));
const names = [...new Set([
  ...header.matchAll(/\b(pear_[A-Za-z_]+)\s*\(/g),
  ...scalar.matchAll(/\b(pear_ir_[A-Za-z_]+)\s*\(/g),
].map(match => match[1]))];
const missing = names.filter(name => !symbols.has(name));
console.log(`${names.length} declared ABI functions checked; missing: ${missing.join(", ") || "none"}`);
if (missing.length) process.exit(1);
' "$cache/symbols.txt" "$root/runtime/pear_scalar.h" "$root/runtime/pear_runtime.h" \
  "$root/runtime/pear_task.h" "$root/runtime/pear_scheduler.h" > "$cache/abi.log"
ASAN_OPTIONS=detect_leaks=1 LSAN_OPTIONS="suppressions=$root/runtime/tests/$leak_suppressions" \
  run_tests sanitized sanitizer.log
build_tests thread-sanitized -fsanitize=thread
run_tests thread-sanitized tsan.log
(cd "$cache" && env "$library_path" PEAR_WORKERS=4 "$timeout" --kill-after=5s 180s \
  ./thread-sanitized --async-tasks >> tsan.log 2>&1)
build_tests coverage --coverage
run_tests coverage tests.log
(cd "$cache" && "${gcov[@]}" -o coverage-runtime_test.gcno "$root/runtime/pear_runtime.c" > gcov.log 2>&1)
node "$root/.groundwork/scripts/runtime-coverage.mjs" "$root" "$cache/$coverage_input" "$cache/coverage.json" | tee "$cache/report.txt"
cat "$cache/tests.log" "$cache/sanitizer.log" "$cache/tsan.log"
printf 'Runtime evidence: %s\n' "$cache"
