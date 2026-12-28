#!/usr/bin/env bash
set -euo pipefail

if [[ $(uname -s) != Linux ]]; then
  echo 'The X11 desktop check requires Linux.' >&2
  exit 2
fi

out=${GROUNDWORK_EVIDENCE_DIR:-.groundwork/tmp/linux-desktop/evidence}
mkdir -p "$out"
exec > >(tee "$out/linux-ui.log") 2>&1

# Build before starting the desktop. Use Cargo's executable path, including a custom target dir.
cargo test --locked --release -j3 -p pear-ui-host --features native-check --test native \
  --no-run --message-format=json-render-diagnostics > "$out/native-build.jsonl"

# IBus puts a socket here. A socket path must be shorter than 108 bytes.
runtime=$(mktemp -d)
trap 'rm -rf "$runtime"' EXIT
unset WAYLAND_DISPLAY WINIT_X11_SCALE_FACTOR AT_SPI_BUS_ADDRESS IBUS_ADDRESS
export HOME="$runtime" XDG_RUNTIME_DIR="$runtime" XDG_CONFIG_HOME="$runtime/config" XDG_CACHE_HOME="$runtime/cache"
export LANG=C.UTF-8 LC_ALL=C.UTF-8 XMODIFIERS=@im=ibus IBUS_ENABLE_CTRL_SHIFT_U=1
export GSETTINGS_BACKEND=memory PEAR_UI_X11_CHECK=1 WGPU_BACKEND=vulkan
drivers=(/usr/share/vulkan/icd.d/lvp_icd*.json)
export VK_DRIVER_FILES="${drivers[0]}"
timeout 60s xvfb-run -a -s '-noreset -screen 0 1600x1000x24' dbus-run-session -- \
  /usr/bin/python3 -Iu .groundwork/scripts/check-ui-linux.py "$out"
