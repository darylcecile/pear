#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 2 ]]; then
  echo "Usage: bash smoke-release.sh TOOLKIT_DIRECTORY WORK_DIRECTORY" >&2
  exit 2
fi
toolkit=$(realpath "$1")
mkdir -p "$2"
work=$(realpath "$2")
mkdir "$work/project" "$work/tool-scratch"
export TMPDIR="$work/tool-scratch"
cd "$work/project"
pear="$toolkit/bin/pear"
test -s "$toolkit/lib/libpear_runtime.a"
test -s "$toolkit/share/pear/runtime/pear_runtime.c"
test -s "$toolkit/share/pear/runtime/pear_runtime.h"
"$pear" --version | tee "$work/version.txt"
grep -q '^pear ' "$work/version.txt"
"$pear" --help > "$work/help.txt"
grep -q 'Usage: pear' "$work/help.txt"
cat > main.pr <<'EOF'
import std.maths as maths

fn fib(n: Nat) -> Nat {
  var (a, b) = (0, 1)
  repeat n {
    (a, b) = (b, a + b)
  }
  return a
}

log(maths.max(fib(10), fib(5)))
log("green pear".replace("green", "ripe"))
log("  PEAR  ".trim().to_ascii_lowercase())
EOF
"$pear" check main.pr --no-cache --json > "$work/check.json"
"$pear" run main.pr --no-cache --json > "$work/run.json"
"$pear" compile main.pr --no-cache --target native -o ./main --json > "$work/compile.json"
./main > "$work/native.txt"
python3 - "$work" <<'PY'
import json
import pathlib
import sys

work = pathlib.Path(sys.argv[1])
expected = "55\nripe pear\npear\n"
for command in ("check", "run", "compile"):
    result = json.loads((work / f"{command}.json").read_text())
    assert result["ok"] and result["exit_code"] == 0, (command, result)
    if command == "run":
        assert result["stdout"] == expected, result
assert (work / "native.txt").read_text() == expected
print("PASS: unpacked version/help/check/JIT/native build and embedded stdlib")
PY
