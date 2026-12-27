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
lsp="$toolkit/bin/pear-lsp"
if [[ $(uname -s) == Darwin ]]; then
  lipo "$pear" -verify_arch arm64
  codesign --verify --strict "$pear"
  lipo "$lsp" -verify_arch arm64
  codesign --verify --strict "$lsp"
fi
test -s "$toolkit/lib/libpear_runtime.a"
test -s "$toolkit/share/pear/runtime/pear_runtime.c"
test -s "$toolkit/share/pear/runtime/pear_process.c"
test -s "$toolkit/share/pear/runtime/pear_cli.c"
test -s "$toolkit/share/pear/runtime/pear_std.c"
test -s "$toolkit/share/pear/runtime/pear_packed.c"
test -s "$toolkit/share/pear/runtime/pear_document.c"
test -s "$toolkit/share/pear/runtime/pear_batch.c"
test -s "$toolkit/share/pear/runtime/pear_native.h"
test -s "$toolkit/share/pear/runtime/pear_regex.c"
test -s "$toolkit/share/pear/runtime/pear_captures.c"
test -s "$toolkit/share/pear/runtime/pear_unicode.c"
test -s "$toolkit/share/pear/runtime/pear_categories.inc"
test -s "$toolkit/share/pear/runtime/pear_runtime.h"
test -s "$toolkit/share/pear/runtime/pear_scalar.h"
for file in window.h bindings.c gtk.c appkit.m; do
  test -s "$toolkit/share/pear/runtime/desktop/$file"
done
"$pear" --version | tee "$work/version.txt"
grep -q '^pear ' "$work/version.txt"
"$pear" --help > "$work/help.txt"
grep -q 'Usage: pear' "$work/help.txt"
cat > fib.pr <<'EOF'
fn fib(n: Nat) -> Nat {
  var (a, b) = (0, 1)
  repeat n {
    (a, b) = (b, a + b)
  }
  return a;
}

log(fib(10)) // 55
EOF
legacy="$work/legacy"
mkdir -p "$legacy/bin" "$legacy/share/pear/runtime"
cp "$pear" "$legacy/bin/pear"
cp "$toolkit/share/pear/runtime/"*.{c,h,inc} "$legacy/share/pear/runtime/"
ln -s "$legacy/bin/pear" "$work/pear"
"$work/pear" run fib.pr > "$work/legacy-fib.txt"
grep -qx '55' "$work/legacy-fib.txt"
cat > headless.pr <<'EOF'
import std.ui as ui
view Welcome() { Heading("Welcome") }
var window = try ui.test(view { Welcome() })
log(ui.find(window, "heading", "Welcome") != 0)
ui.close(mut window)
EOF
"$pear" run headless.pr > "$work/headless-jit.txt"
"$pear" compile headless.pr --target native -o ./headless
./headless > "$work/headless-native.txt"
grep -qx 'true' "$work/headless-jit.txt"
grep -qx 'true' "$work/headless-native.txt"
if "$work/pear" run headless.pr > "$work/legacy-ui.txt" 2>&1; then
  echo "The older toolkit must report a missing UI host" >&2
  exit 1
fi
grep -q 'std.ui requires libpear_ui_host' "$work/legacy-ui.txt"
if "$pear" compile headless.pr --target wasm > "$work/wasm-ui.txt" 2>&1; then
  echo "WebAssembly must reject std.ui" >&2
  exit 1
fi
grep -q 'std.ui requires a native target' "$work/wasm-ui.txt"
cat > headless-test.pr <<'EOF'
import std.testing.{ assert, test }
import std.ui as ui
view Form() {
  var enabled = false
  Column(style: ui.Style(align: ui.begin, justify: ui.center)) {
    Checkbox(mut enabled, label: "Enabled")
    Button("Remove", name: "Remove draft")
    Button("Remove", name: "Remove copy")
    if enabled { Status("Ready") }
  }
}
fn draw(mut w: ui.Ui) { ui.draw(mut w, view { Form() }) }
@test("UI state survives a click")
fn click() {
  var w = try ui.open("Preferences", headless: true)
  draw(mut w)
  try assert(ui.find(w, "button", "Remove draft") != 0)
  try assert(ui.find(w, "button", "Remove") == 0)
  try assert(len(ui.audit(w)) == 0)
  let id = ui.find(w, "checkbox", "Enabled")
  try assert(id != 0)
  ui.click(mut w, id)
  draw(mut w)
  try assert(ui.find(w, "status", "Ready") != 0)
  ui.close(mut w)
}
EOF
"$pear" test headless-test.pr > "$work/headless-test.txt"
grep -qx '1 passed; 0 failed' "$work/headless-test.txt"
printf 'import std.desktop as desk\nlog("desktop")\n' > desktop.pr
if "$work/pear" run desktop.pr > "$work/legacy-desktop.txt" 2>&1; then
  echo "Expected the older toolkit to reject desktop programs" >&2
  exit 1
fi
grep -Eq 'cannot read Pear runtime file .*/legacy/.*runtime/desktop/window\.h:' \
  "$work/legacy-desktop.txt"
python3 - "$lsp" "$PWD/fib.pr" <<'PY'
import json
import pathlib
import subprocess
import sys

def frame(message):
    body = json.dumps({"jsonrpc": "2.0", **message}).encode()
    return f"Content-Length: {len(body)}\r\n\r\n".encode() + body

uri = pathlib.Path(sys.argv[2]).as_uri()
requests = [
    {"id": 1, "method": "initialize", "params": {}},
    {"method": "initialized", "params": {}},
    {"method": "textDocument/didOpen", "params": {"textDocument": {
        "uri": uri, "languageId": "pear", "version": 1, "text": "let broken: Nat = false\n",
    }}},
    {"id": 2, "method": "shutdown"},
    {"method": "exit"},
]
result = subprocess.run(
    [sys.argv[1]], input=b"".join(map(frame, requests)), stdout=subprocess.PIPE,
    check=True, timeout=15,
)
messages = []
remaining = result.stdout
while remaining:
    header, remaining = remaining.split(b"\r\n\r\n", 1)
    length = int(header.removeprefix(b"Content-Length: "))
    messages.append(json.loads(remaining[:length]))
    remaining = remaining[length:]
assert any(m.get("id") == 1 and "capabilities" in m.get("result", {}) for m in messages), messages
assert any(
    m.get("method") == "textDocument/publishDiagnostics"
    and m["params"]["uri"] == uri
    and any(d["severity"] == 1 for d in m["params"]["diagnostics"])
    for m in messages
), messages
print("PASS: unpacked pear-lsp initializes and diagnoses an open document")
PY
cat > main.pr <<'EOF'
import std.maths as maths
import std.regex as regex
import std.process as process
import std.crypto as crypto
import std.terminal as term

fn fib(n: Nat) -> Nat {
  var (a, b) = (0, 1)
  repeat n {
    (a, b) = (b, a + b)
  }
  return a
}

fn apply(n: Nat, f: fn(Nat) -> Nat) -> Nat { f(n) }
try term.write(maths.max(apply(10, fib), fib(5)).to_string() + "\n")
log("green pear".replace("green", "ripe"))
log("  PEAR  ".trim().to_ascii_lowercase())
let code = try regex.compile("^\\p{Lu}{2}([0-9]+)$")
log(regex.is_match(code, "AB42"))
let parts = try regex.captures(code, "AB42")
log(parts[1].text)
let child = try process.run("printf", ["%s", "pear $HOME"])
log(child.stdout)
log(child.exit_code)
log(try crypto.sha256("abc".bytes()))
EOF
"$pear" check main.pr --no-cache --json > "$work/check.json"
"$pear" run main.pr --no-cache --json > "$work/run.json"
"$pear" compile main.pr --no-cache --target native -o ./main --json > "$work/compile.json"
./main > "$work/native.txt"
if [[ $(uname -s) == Darwin ]]; then
  printf 'log("rebuilt")\n' > main.pr
  "$pear" compile main.pr --target native -o ./main
  codesign --verify --strict ./main
  [[ $(./main) == rebuilt ]]
fi
python3 - "$work" <<'PY'
import hashlib
import json
import pathlib
import sys

work = pathlib.Path(sys.argv[1])
expected = "55\nripe pear\npear\ntrue\n42\npear $HOME\n0\n"
expected += hashlib.sha256(b"abc").hexdigest() + "\n"
for command in ("check", "run", "compile"):
    result = json.loads((work / f"{command}.json").read_text())
    assert result["ok"] and result["exit_code"] == 0, (command, result)
    if command == "run":
        assert result["stdout"] == expected, result
assert (work / "native.txt").read_text() == expected
print("PASS: unpacked version/help/check/JIT/native build, headless UI and embedded stdlib")
PY
