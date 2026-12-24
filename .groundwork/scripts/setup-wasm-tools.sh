#!/usr/bin/env bash
set -euo pipefail
root=.groundwork/backend-tools
mkdir -p "$root"
fetch() {
  local url="$1" file="$2" digest="$3"
  if [[ ! -f "$root/$file" ]]; then
    curl --fail --location --silent --show-error "$url" -o "$root/$file"
  fi
  printf '%s  %s\n' "$digest" "$root/$file" | shasum -a 256 -c
}
fetch \
  https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-27/wasi-sysroot-27.0.tar.gz \
  wasi-sysroot-27.0.tar.gz \
  7110ac48f5d0b1f6ab67d57aecf52450540dddd790cafdc45f0fdfb429bdab84
fetch \
  https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-27/libclang_rt-27.0.tar.gz \
  libclang_rt-27.0.tar.gz \
  9e0f382110a3cf9196f02432c8f2e54d151515de36f9311c8c16073f6e6b16d3
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)
    host=wasmtime-v52.0.1-x86_64-linux
    digest=d9ba28a44c5eef07c6ca9290264433087895a601aef48ba7ea37d92922fdca9b ;;
  Darwin-arm64)
    host=wasmtime-v52.0.1-aarch64-macos
    digest=3b4db97627b6f58737f9fda994a861a49a38044382eaf357625233361fa57ef3 ;;
  *) echo "Unsupported Wasmtime host: $(uname -sm)" >&2; exit 1 ;;
esac
fetch "https://github.com/bytecodealliance/wasmtime/releases/download/v52.0.1/$host.tar.xz" \
  "$host.tar.xz" "$digest"
tar -xzf "$root/wasi-sysroot-27.0.tar.gz" -C "$root"
tar -xzf "$root/libclang_rt-27.0.tar.gz" -C "$root"
tar -xJf "$root/$host.tar.xz" -C "$root"
cp "$root/libclang_rt-27.0/wasm32-unknown-wasi/libclang_rt.builtins.a" \
  "$root/wasi-sysroot-27.0/lib/wasm32-wasi/libclang_rt.builtins-wasm32.a"
"$root/$host/wasmtime" --version
printf '%s\n' \
  'Set PEAR_WASI_SYSROOT to .groundwork/backend-tools/wasi-sysroot-27.0.' \
  "Set PEAR_WASM_HOST to $root/$host/wasmtime."
