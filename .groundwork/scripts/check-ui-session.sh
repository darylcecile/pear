#!/usr/bin/env bash
set -euo pipefail
export CARGO_BUILD_JOBS=3
case "$(uname -s)" in
  Darwin) library="libpear_ui_host.dylib" ;;
  Linux) library="libpear_ui_host.so" ;;
  *) echo "UI C contract needs a Unix host" >&2; exit 2 ;;
esac
cargo build --locked -p pear-ui-host
target="${CARGO_TARGET_DIR:-target}"
case "$target" in
  /*) ;;
  *) target="$PWD/$target" ;;
esac
export PEAR_UI_C_LIB="$target/debug/$library"
cargo test --locked -p pear-ui-host
