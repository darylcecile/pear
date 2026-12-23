#!/usr/bin/env bash
set -euo pipefail
: "${LLVM_COV:?Set LLVM_COV to the llvm-cov that matches rustc}"
: "${LLVM_PROFDATA:?Set LLVM_PROFDATA to the llvm-profdata that matches rustc}"
work=.groundwork/backend-tools/coverage
mkdir -p "$work/profiles"
find "$work/profiles" -name '*.profraw' -type f -delete
export LLVM_PROFILE_FILE="$PWD/$work/profiles/%p-%m.profraw"
export CARGO_TARGET_DIR="$PWD/target/backend-coverage"
export RUSTFLAGS="-C instrument-coverage -C link-dead-code -C opt-level=0"
cargo test -p pear-backend --message-format=json > "$work/tests.jsonl"
"$LLVM_PROFDATA" merge -sparse "$work"/profiles/*.profraw -o "$work/coverage.profdata"
mapfile -t objects < <(node - "$work/tests.jsonl" <<'NODE'
const fs = require("node:fs");
for (const line of fs.readFileSync(process.argv[2], "utf8").split("\n")) {
  try {
    const event = JSON.parse(line);
    if (event.reason === "compiler-artifact" && event.profile.test && event.executable)
      console.log(event.executable);
  } catch {}
}
NODE
)
if [[ ${#objects[@]} -eq 0 ]]; then
  echo 'No backend test executables found.' >&2
  exit 1
fi
args=("${objects[0]}")
for object in "${objects[@]:1}"; do args+=(-object "$object"); done
mapfile -t sources < <(find "$PWD/crates/pear-backend/src" -type f -name '*.rs' | sort)
"$LLVM_COV" export "${args[@]}" -instr-profile="$work/coverage.profdata" "${sources[@]}" > "$work/coverage.json"
"$LLVM_COV" show "${args[@]}" -instr-profile="$work/coverage.profdata" "${sources[@]}" > "$work/annotated.txt"
node - "$work/coverage.json" <<'NODE'
const fs = require("node:fs");
const report = JSON.parse(fs.readFileSync(process.argv[2], "utf8"));
const files = report.data[0].files.filter(file => file.filename.includes("/crates/pear-backend/src/"));
let lines = 0, coveredLines = 0, regions = 0, coveredRegions = 0;
for (const file of files) {
  const summary = file.summary;
  lines += summary.lines.count; coveredLines += summary.lines.covered;
  regions += summary.regions.count; coveredRegions += summary.regions.covered;
  console.log(`${file.filename}: lines ${summary.lines.percent.toFixed(2)}%; regions ${summary.regions.percent.toFixed(2)}%`);
}
const linePercent = 100 * coveredLines / lines, regionPercent = 100 * coveredRegions / regions;
console.log(`Backend: ${coveredLines}/${lines} lines (${linePercent.toFixed(2)}%), ${coveredRegions}/${regions} regions (${regionPercent.toFixed(2)}%).`);
if (linePercent < 95 || regionPercent < 95) process.exitCode = 1;
NODE
