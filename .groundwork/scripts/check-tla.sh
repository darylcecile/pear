#!/usr/bin/env bash
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
if [[ "$PWD" != "$root" ]]; then
  echo "Run this script from the repository root." >&2
  exit 2
fi

version=1.8.0
checksum=b6cd3c359d6b9f5ee8af6699fb8e0e87606cbbff644954fbe79fd8f4b68da6f7
url="https://github.com/tlaplus/tlaplus/releases/download/v${version}/tla2tools.jar"
cache="$root/.groundwork/tmp/tla-tools/$version"
jar="$cache/tla2tools.jar"
run="$(date -u +%Y%m%dT%H%M%SZ)-$$"
work="$root/.groundwork/tmp/tla-work-$run"
evidence="${GROUNDWORK_EVIDENCE_DIR:-$root/.groundwork/tmp/tla-runs/$run}"

for tool in java curl sha256sum timeout awk grep; do
  command -v "$tool" >/dev/null || { echo "Missing tool: $tool" >&2; exit 2; }
done
mkdir -p -- "$cache" "$evidence"
mkdir -- "$work"
trap 'rm -rf -- "$work"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
mkdir -- "$work/java-tmp"
evidence="$(cd -- "$evidence" && pwd)"

fail() {
  echo "FAIL: $*" >&2
  echo "Evidence: $evidence" >&2
  exit 1
}

if [[ ! -f "$jar" ]]; then
  curl --fail --location --silent --show-error --retry 2 \
    --connect-timeout 20 --max-time 120 "$url" -o "$work/tla2tools.jar"
  printf '%s  %s\n' "$checksum" "$work/tla2tools.jar" | sha256sum --check --status \
    || fail "Downloaded TLC checksum does not match the pinned release."
  mv -- "$work/tla2tools.jar" "$jar"
fi
printf '%s  %s\n' "$checksum" "$jar" | sha256sum --check --status \
  || fail "Cached TLC checksum does not match the pinned release."
{
  printf 'TLA+ tools: %s\nURL: %s\nSHA-256: %s\n' "$version" "$url" "$checksum"
  java -version 2>&1
} > "$evidence/tooling.txt"
: > "$evidence/commands.txt"
: > "$evidence/summary.txt"

run_model() {
  local name="$1" module="$2" config="$3" expected="$4" code=0
  local log="$evidence/$name.log"
  local command=(java "-Djava.io.tmpdir=$work/java-tmp" -XX:+UseParallelGC -Xmx512m
    -cp "$jar" tlc2.TLC -workers 1 -seed 1 -fp 0 -noGenerateSpecTE
    -metadir "$work/$name" -dump "$evidence/$name.dump"
    -config "verification/tla/$config.cfg" "verification/tla/$module.tla")
  printf '%q ' timeout 90s "${command[@]}" >> "$evidence/commands.txt"
  printf '\n' >> "$evidence/commands.txt"
  timeout 90s "${command[@]}" > "$log" 2>&1 || code=$?
  printf '%s exit=%s expected=%s\n' "$name" "$code" "$expected" \
    | tee -a "$evidence/summary.txt"
  if [[ "$code" != "$expected" ]]; then
    cat "$log" >&2
    fail "$name returned an unexpected exit status."
  fi
  if [[ "$expected" == 0 ]]; then
    grep -Fq "Model checking completed. No error has been found." "$log" \
      || fail "$name did not finish an exhaustive check."
    if grep -q '^Error:' "$log"; then
      fail "$name reported a TLC error."
    fi
  else
    grep -Fq "Error: Invariant PassingCompletion is violated." "$log" \
      || fail "$name did not report the expected invariant violation."
    grep -Fq 'phase = "Completed"' "$log" \
      || fail "$name did not retain a completion counterexample."
    [[ "$(grep -c '^Error:' "$log")" == 2 ]] \
      || fail "$name reported an additional error."
    grep -Fq "Error: The behavior up to this point is:" "$log" \
      || fail "$name did not retain its counterexample trace."
  fi
  grep -E '[0-9]+ states generated, [0-9]+ distinct states found' "$log" \
    | tee -a "$evidence/summary.txt"
}

assert_count() {
  local name="$1" pattern="$2" expected="$3" count
  count="$(awk -v pattern="$pattern" '$0 ~ pattern {n++} END {print n+0}' \
    "$evidence/$name.dump")"
  [[ "$count" == "$expected" ]] \
    || fail "$name: expected $expected matches for $pattern; found $count."
  printf '%s: %s = %s\n' "$name" "$pattern" "$count" \
    | tee -a "$evidence/summary.txt"
}

run_model quiz Quiz Quiz 0
assert_count quiz '^State [0-9]+:' 123
assert_count quiz 'phase = "Completed"' 21
run_model quiz-blocked Quiz QuizBlocked 0
assert_count quiz-blocked '^State [0-9]+:' 102
assert_count quiz-blocked 'phase = "Completed"' 0
run_model quiz-missing-guard Quiz QuizMissingGuard 12
run_model ownership Ownership Ownership 0
grep -Eq 'readers = .*"reader1".*"reader2"' "$evidence/ownership.dump" \
  || fail "The ownership model did not reach two concurrent readers."
grep -Fq 'writer = "writer"' "$evidence/ownership.dump" \
  || fail "The ownership model did not reach a mutable borrow."
grep -Fq 'releasedBy = "store"' "$evidence/ownership.dump" \
  || fail "The ownership model did not reach cleanup after take."
echo "ownership: two readers, a mutable borrow, and new-owner cleanup are reachable." \
  | tee -a "$evidence/summary.txt"
run_model tasks Tasks Tasks 0
run_model tasks-live Tasks TasksLive 0
awk 'BEGIN {RS=""}
  /phase = "Exited"/ && /awaited = \{\}/ && /firstFailure = "none"/ &&
    /Succeeded/ && !/Unstarted/ {found=1}
  END {exit !found}' "$evidence/tasks.dump" \
  || fail "The task model did not join successful tasks without await."
awk 'BEGIN {RS=""}
  /phase = "Exited"/ && /Cancelled/ && /Failed/ {found=1}
  END {exit !found}' "$evidence/tasks.dump" \
  || fail "The task model did not join a failed task and a cancelled sibling."
echo "tasks: successful implicit join and failed/cancelled sibling join are reachable." \
  | tee -a "$evidence/summary.txt"
echo "PASS: finite safety, quiz reachability, and fair task termination." \
  | tee -a "$evidence/summary.txt"
echo "Evidence: $evidence"
