#!/usr/bin/env bash
set -euo pipefail

[[ $(uname -sm) == 'Darwin arm64' ]] || { echo "Requires Apple Silicon macOS" >&2; exit 1; }
ruby -c Formula/pear.rb
mkdir -p .groundwork/cache
work=$(mktemp -d "$PWD/.groundwork/cache/macos.XXXXXX")
mkdir -p "$work/.groundwork/cache/runtime"
openssl=$(brew --prefix openssl@3)
xcrun clang -std=c11 -g -fsanitize=address,undefined -fno-sanitize-recover=all \
  -isystem "$openssl/include" runtime/tests/runtime_test.c -o "$work/runtime-tests" \
  -lcurl "$openssl/lib/libcrypto.3.dylib"
(cd "$work" && ./runtime-tests)
rm "$work/runtime-tests"
rmdir "$work/.groundwork/cache/runtime" "$work/.groundwork/cache" "$work/.groundwork" "$work"
bash .groundwork/scripts/check-runtime-wasm.sh
bash .groundwork/scripts/check-benchmarks.sh
