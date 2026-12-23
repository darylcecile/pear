#!/usr/bin/env bash
set -euo pipefail

root=$(pwd)
cache=.groundwork/cache/verifier-coverage
mkdir -p "$cache/profiles" "$cache/scratch" "$cache/objects"
export TMPDIR="$root/$cache/scratch"
export CARGO_TARGET_DIR="$root/$cache/target"
export LLVM_PROFILE_FILE="$root/$cache/profiles/%p-%m.profraw"
export RUSTFLAGS="${RUSTFLAGS:-} -C instrument-coverage -C link-dead-code -C opt-level=0 -C codegen-units=1"
cov=${LLVM_COV:-llvm-cov}
profdata=${LLVM_PROFDATA:-llvm-profdata}
if ! command -v "$cov" >/dev/null || ! command -v "$profdata" >/dev/null; then
  echo "Set LLVM_COV and LLVM_PROFDATA to tools matching rustc." >&2
  exit 2
fi
find "$cache/profiles" -name '*.profraw' -delete
cargo test -p pear-verifier --all-targets --all-features --message-format=json > "$cache/cargo.jsonl"
mapfile -t objects < <(node -e '
const fs = require("node:fs");
for (const line of fs.readFileSync(process.argv[1], "utf8").split("\n")) {
  if (!line.startsWith("{")) continue;
  const item = JSON.parse(line);
  if (item.reason === "compiler-artifact" && item.profile.test && item.executable)
    console.log(item.executable);
}
' "$cache/cargo.jsonl")
mapfile -t archives < <(node -e '
const fs = require("node:fs");
for (const line of fs.readFileSync(process.argv[1], "utf8").split("\n")) {
  if (!line.startsWith("{")) continue;
  const item = JSON.parse(line);
  if (item.reason === "compiler-artifact" && item.target.name === "pear_verifier")
    for (const file of item.filenames) if (file.endsWith(".rlib")) console.log(file);
}
' "$cache/cargo.jsonl")
for archive in "${archives[@]}"; do
  directory="$root/$cache/objects/$(basename "$archive" .rlib)"
  mkdir -p "$directory"
  find "$directory" -name '*.o' -delete
  (cd "$directory" && ar x "$archive")
  while IFS= read -r object; do objects+=("$object"); done < <(find "$directory" -name '*.o' -type f)
done
if [ "${#objects[@]}" -eq 0 ]; then
  echo "No verifier coverage objects were produced." >&2
  exit 1
fi
"$profdata" merge -sparse "$cache"/profiles/*.profraw -o "$cache/coverage.profdata"
arguments=("${objects[0]}")
for object in "${objects[@]:1}"; do arguments+=(-object "$object"); done
"$cov" report "${arguments[@]}" -instr-profile="$cache/coverage.profdata" "$root/crates/pear-verifier/src" | tee "$cache/report.txt"
"$cov" export "${arguments[@]}" -instr-profile="$cache/coverage.profdata" "$root/crates/pear-verifier/src" > "$cache/coverage.json"
node -e '
const fs = require("node:fs");
const report = JSON.parse(fs.readFileSync(process.argv[1], "utf8"));
const files = report.data[0].files;
for (const name of fs.readdirSync("crates/pear-verifier/src").filter(name => name.endsWith(".rs"))) {
  if (!files.some(file => file.filename.endsWith("/crates/pear-verifier/src/" + name))) {
    const declarationsOnly = fs.readFileSync("crates/pear-verifier/src/" + name, "utf8")
      .split("\n").every(line => /^\s*(\/\/.*|(?:pub )?(?:mod|use) .*;)?\s*$/.test(line));
    if (!declarationsOnly) throw new Error("Missing implementation coverage: " + name);
    console.log(`${name}: declaration-only module, zero executable regions`);
  }
}
for (const metric of ["lines", "regions"]) {
  const value = report.data[0].totals[metric];
  console.log(`Verifier ${metric}: ${value.covered}/${value.count} (${value.percent.toFixed(2)}%)`);
  if (value.covered * 100 < value.count * 95) process.exitCode = 1;
}
' "$cache/coverage.json"
if [ -n "${GROUNDWORK_EVIDENCE_DIR:-}" ]; then
  cp "$cache/report.txt" "$cache/coverage.json" "$GROUNDWORK_EVIDENCE_DIR/"
fi
