#!/usr/bin/env bash
set -euo pipefail

root=$(pwd)
work=.groundwork/cache/checker-coverage
mkdir -p "$work/profiles" "$work/tmp"
export TMPDIR="$root/$work/tmp"
export CARGO_TARGET_DIR="$root/$work/target"
export LLVM_PROFILE_FILE="$root/$work/profiles/%p-%m.profraw"
export RUSTFLAGS="${RUSTFLAGS:-} -C instrument-coverage"
cov=${LLVM_COV:-llvm-cov}
profdata=${LLVM_PROFDATA:-llvm-profdata}
find "$work/profiles" -name '*.profraw' -delete
cargo test -p pear-checker --message-format=json > "$work/cargo.jsonl"
mapfile -t objects < <(node -e '
const fs = require("node:fs");
for (const line of fs.readFileSync(process.argv[1], "utf8").split("\n")) {
  if (!line.startsWith("{")) continue;
  const artifact = JSON.parse(line);
  if (artifact.reason === "compiler-artifact" && artifact.profile.test && artifact.executable)
    console.log(artifact.executable);
}
' "$work/cargo.jsonl")
"$profdata" merge -sparse "$work"/profiles/*.profraw -o "$work/coverage.profdata"
args=("${objects[0]}")
for object in "${objects[@]:1}"; do args+=(-object "$object"); done
"$cov" report "${args[@]}" -instr-profile="$work/coverage.profdata" "$root/crates/pear-checker/src" | tee "$work/report.txt"
"$cov" export "${args[@]}" -instr-profile="$work/coverage.profdata" "$root/crates/pear-checker/src" > "$work/coverage.json"
"$cov" show "${args[@]}" -instr-profile="$work/coverage.profdata" "$root/crates/pear-checker/src" > "$work/annotated.txt"
if [ -n "${GROUNDWORK_EVIDENCE_DIR:-}" ]; then
  cp "$work/report.txt" "$work/coverage.json" "$work/annotated.txt" "$GROUNDWORK_EVIDENCE_DIR/"
fi
node -e '
const fs = require("node:fs");
const totals = JSON.parse(fs.readFileSync(process.argv[1], "utf8")).data[0].totals;
if (totals.lines.percent < 95 || totals.regions.percent < 95) process.exit(1);
' "$work/coverage.json"
