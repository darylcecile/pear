#!/usr/bin/env bash
set -euo pipefail
root=$(pwd)
cache="$root/.groundwork/cache/runtime-metadata-$$"
mkdir -p "$cache/profiles" "$cache/compiler-scratch"
export TMPDIR="$cache/compiler-scratch"
export CARGO_TARGET_DIR="$root/.groundwork/cache/runtime-metadata-target"
export LLVM_PROFILE_FILE="$cache/profiles/%p-%m.profraw"
export RUSTFLAGS="${RUSTFLAGS:-} -C instrument-coverage"
cov=${LLVM_COV:-llvm-cov}
profdata=${LLVM_PROFDATA:-llvm-profdata}
command -v "$cov" >/dev/null
command -v "$profdata" >/dev/null
cargo test -p pear-runtime --message-format=json > "$cache/cargo.jsonl" 2> "$cache/build.log"
mapfile -t objects < <(node -e '
const fs = require("node:fs");
for (const line of fs.readFileSync(process.argv[1], "utf8").split("\n")) {
  if (!line.startsWith("{")) continue;
  const value = JSON.parse(line);
  if (value.reason === "compiler-artifact" && value.profile.test && value.executable) console.log(value.executable);
}' "$cache/cargo.jsonl")
test "${#objects[@]}" -gt 0
"$profdata" merge -sparse "$cache"/profiles/*.profraw -o "$cache/coverage.profdata"
arguments=("${objects[0]}")
for object in "${objects[@]:1}"; do arguments+=(-object "$object"); done
"$cov" report "${arguments[@]}" -instr-profile="$cache/coverage.profdata" "$root/crates/pear-runtime/src" | tee "$cache/report.txt"
"$cov" export "${arguments[@]}" -instr-profile="$cache/coverage.profdata" "$root/crates/pear-runtime/src" > "$cache/coverage.json"
node -e '
const fs = require("node:fs");
const report = JSON.parse(fs.readFileSync(process.argv[1], "utf8"));
const percent = report.data[0].totals.lines.percent;
console.log(`Runtime metadata implementation line coverage: ${percent.toFixed(2)}%`);
if (percent < 95) process.exit(1);
' "$cache/coverage.json"
if [ -n "${GROUNDWORK_EVIDENCE_DIR:-}" ]; then
  cp "$cache/"{report.txt,coverage.json,build.log,cargo.jsonl} "$GROUNDWORK_EVIDENCE_DIR/"
fi
printf 'Metadata evidence: %s\n' "$cache"
