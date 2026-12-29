#!/usr/bin/env bash
set -euo pipefail
root=$(pwd)
cache="$root/.groundwork/cache/runtime-wasm-$$"
mkdir -p "$cache/compiler-scratch"
export TMPDIR="$cache/compiler-scratch"
if [[ $(uname -sm) == 'Darwin arm64' ]]; then
  clang=${PEAR_CLANG:-"$(brew --prefix llvm@20)/bin/clang"}
  linker=${PEAR_WASM_LD:-"$(brew --prefix lld@20)/bin/wasm-ld"}
  platform=aarch64-macos
else
  clang=${PEAR_CLANG:-clang}
  linker=${PEAR_WASM_LD:-wasm-ld}
  platform=x86_64-linux
fi
sysroot=${PEAR_WASI_SYSROOT:-"$root/.groundwork/backend-tools/wasi-sysroot-27.0"}
host=${PEAR_WASMTIME:-${PEAR_WASM_HOST:-"$root/.groundwork/backend-tools/wasmtime-v52.0.1-$platform/wasmtime"}}
test -f "$sysroot/lib/wasm32-wasi/crt1-command.o"
test -x "$host"
run_build() {
  printf 'command:' >> "$cache/build.log"
  printf ' %q' "$@" >> "$cache/build.log"
  printf '\n' >> "$cache/build.log"
  local status=0
  "$@" >> "$cache/build.log" 2>&1 || status=$?
  printf 'exit status: %s\n' "$status" >> "$cache/build.log"
  if (( status != 0 )); then tail -40 "$cache/build.log" >&2; fi
  return "$status"
}
run_build "$clang" --version
run_build "$linker" --version
run_build "$clang" --target=wasm32-wasi --sysroot="$sysroot" -std=c11 -Wall -Wextra -Werror -DPEAR_ASYNC \
  -I "$root/runtime" -c "$root/runtime/pear_runtime.c" -o "$cache/runtime.o"
run_build "$clang" --target=wasm32-wasi --sysroot="$sysroot" -std=c11 -Wall -Wextra -Werror -DPEAR_ASYNC \
  -I "$root/runtime" -c "$root/runtime/tests/wasm_test.c" -o "$cache/test.o"
run_build "$linker" -L "$sysroot/lib/wasm32-wasi" "$sysroot/lib/wasm32-wasi/crt1-command.o" \
  "$cache/test.o" "$cache/runtime.o" -lc -lm "$sysroot/lib/wasm32-wasi/libclang_rt.builtins-wasm32.a" \
  -z stack-size=1048576 -o "$cache/runtime.wasm"
mkdir -p "$cache/replay"
printf '%s\n' '{"version":1,"calls":[{"effect":"std.files.Files","operation":"read","arguments":["key"],"result":{"Ok":"saved"}}]}' \
  > "$cache/replay/record.json"
"$host" --dir="$cache/replay::." "$cache/runtime.wasm" | tee "$cache/tests.log"
if [ -n "${GROUNDWORK_EVIDENCE_DIR:-}" ]; then
  cp "$cache/"{build.log,tests.log,runtime.wasm} "$GROUNDWORK_EVIDENCE_DIR/"
fi
printf 'Wasm runtime evidence: %s\n' "$cache"
