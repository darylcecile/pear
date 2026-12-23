#!/usr/bin/env bash
set -euo pipefail

root=$(pwd)
cache=.groundwork/cache/foundation-coverage
mkdir -p "$cache/profiles" "$cache/tmp"
export TMPDIR="$root/$cache/tmp"
export CARGO_TARGET_DIR="$root/$cache/target"
export LLVM_PROFILE_FILE="$root/$cache/profiles/%p-%m.profraw"
export RUSTFLAGS="${RUSTFLAGS:-} -C instrument-coverage"

cov=${LLVM_COV:-llvm-cov}
profdata=${LLVM_PROFDATA:-llvm-profdata}
if ! command -v "$cov" >/dev/null || ! command -v "$profdata" >/dev/null; then
  echo "Set LLVM_COV and LLVM_PROFDATA to tools matching rustc's LLVM version." >&2
  exit 2
fi

find "$cache/profiles" -name '*.profraw' -delete
cargo test -p pear-core --message-format=json > "$cache/cargo.jsonl"
mapfile -t objects < <(node -e '
const fs = require("node:fs");
for (const line of fs.readFileSync(process.argv[1], "utf8").split("\n")) {
  if (!line.startsWith("{")) continue;
  const item = JSON.parse(line);
  if (item.reason === "compiler-artifact" && item.profile.test && item.executable)
    console.log(item.executable);
}
' "$cache/cargo.jsonl")
if [ "${#objects[@]}" -eq 0 ]; then
  echo "Cargo produced no test executables." >&2
  exit 1
fi
"$profdata" merge -sparse "$cache"/profiles/*.profraw -o "$cache/coverage.profdata"
arguments=("${objects[0]}")
for object in "${objects[@]:1}"; do arguments+=(-object "$object"); done
"$cov" report "${arguments[@]}" -instr-profile="$cache/coverage.profdata" \
  "$root/crates/pear-core/src" | tee "$cache/report.txt"
"$cov" export "${arguments[@]}" -instr-profile="$cache/coverage.profdata" \
  "$root/crates/pear-core/src" > "$cache/coverage.json"
node -e '
const fs = require("node:fs");
const report = JSON.parse(fs.readFileSync(process.argv[1], "utf8"));
const totals = report.data[0].totals;
const percent = totals.lines.percent;
console.log(`Foundation implementation line coverage: ${percent.toFixed(2)}%`);
if (percent < 95) process.exit(1);
' "$cache/coverage.json"

if [ -n "${GROUNDWORK_EVIDENCE_DIR:-}" ]; then
  cp "$cache/report.txt" "$cache/coverage.json" "$GROUNDWORK_EVIDENCE_DIR/"
fi
