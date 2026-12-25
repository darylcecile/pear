#!/usr/bin/env bash
set -euo pipefail
mkdir -p .groundwork/cache
binary=$(mktemp .groundwork/cache/desktop.XXXXXX)
trap 'rm -f "$binary"' EXIT
if [[ $(uname -s) == Darwin ]]; then
  xcrun clang -std=c11 -dynamiclib -fobjc-arc -framework AppKit runtime/desktop/appkit.m -o "$binary"
  exit
fi
flags=$(pkg-config --cflags --libs gtk+-3.0)
read -ra gtk <<< "$flags"
"${PEAR_RUNTIME_CC:-gcc}" -std=c11 -g -Wall -Wextra -Werror -DPEAR_DESKTOP \
  -fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer \
  runtime/tests/runtime_test.c runtime/desktop/gtk.c -o "$binary" \
  "${gtk[@]}" -lcurl -lcrypto -lm -pthread
# GTK holds process-wide caches. The non-GUI driver checks leaks separately.
G_DEBUG=fatal-warnings ASAN_OPTIONS=detect_leaks=0 timeout 30 xvfb-run -a "$binary" --desktop
