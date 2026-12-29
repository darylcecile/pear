#!/usr/bin/env bash
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
if [[ "$PWD" != "$root" ]]; then
  echo "Run this script from the repository root." >&2
  exit 2
fi

version=1.8.0
checksum=660e7b331afbf57249801377f8352d12d953c838bf94e1dedd6b4c42bc6766c8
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

# GNU and macOS sha256sum have different check options but the same output.
matches_checksum() {
  local digest
  digest="$(sha256sum "$1")"
  [[ "${digest%% *}" == "$checksum" ]]
}

if [[ ! -f "$jar" ]]; then
  curl --fail --location --silent --show-error --retry 2 \
    --connect-timeout 20 --max-time 120 "$url" -o "$work/tla2tools.jar"
  matches_checksum "$work/tla2tools.jar" \
    || fail "Downloaded TLC checksum does not match the pinned release."
  mv -- "$work/tla2tools.jar" "$jar"
fi
matches_checksum "$jar" \
  || fail "Cached TLC checksum does not match the pinned release."
{
  printf 'TLA+ tools: %s\nURL: %s\nSHA-256: %s\n' "$version" "$url" "$checksum"
  java -version 2>&1
} > "$evidence/tooling.txt"
: > "$evidence/commands.txt"
: > "$evidence/summary.txt"

# Pass a violated invariant only if the model must fail.
run_model() {
  local name="$1" module="$2" config="$3" violated="${4:-}" expected=0 code=0
  [[ -z "$violated" ]] || expected=12
  local log="$evidence/$name.log"
  local command=(java "-Djava.io.tmpdir=$work/java-tmp" -XX:+UseParallelGC -Xmx512m
    -cp "$jar" tlc2.TLC -workers 1 -seed 1 -fp 0 -noGenerateSpecTE
    -metadir "$work/$name" -dump "$evidence/$name.dump"
    -config "$config" "verification/tla/$module.tla")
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
    grep -Fq "Error: Invariant $violated is violated." "$log" \
      || fail "$name did not report the expected invariant violation."
    [[ "$(grep -c '^Error:' "$log")" == 2 ]] \
      || fail "$name reported an additional error."
    grep -Fq "Error: The behavior up to this point is:" "$log" \
      || fail "$name did not retain its counterexample trace."
  fi
  grep -E '[0-9]+ states generated, [0-9]+ distinct states found' "$log" \
    | tee -a "$evidence/summary.txt"
}

# Check only the named invariant, so that an earlier one cannot hide it.
run_defect() {
  local name="$1" module="$2" defect="$3" violated="$4"
  local config="$evidence/$name.cfg"
  printf 'CONSTANT Defect = "%s"\nSPECIFICATION Spec\nINVARIANT %s\n' \
    "$defect" "$violated" > "$config"
  run_model "$name" "$module" "$config" "$violated"
}

# Require one reachable state that matches every pattern.
assert_reachable() {
  local name="$1" label="$2"
  shift 2
  awk 'BEGIN {RS=""; for (i = 1; i < ARGC - 1; i++) {want[i]=ARGV[i]; ARGV[i]=""}}
    {for (i in want) if ($0 !~ want[i]) next; found=1; exit}
    END {exit !found}' "$@" "$evidence/$name.dump" \
    || fail "$name did not reach: $label."
  printf '%s reaches: %s\n' "$name" "$label" | tee -a "$evidence/summary.txt"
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

run_model quiz Quiz verification/tla/Quiz.cfg
assert_count quiz '^State [0-9]+:' 123
assert_count quiz 'phase = "Completed"' 21
run_model quiz-blocked Quiz verification/tla/QuizBlocked.cfg
assert_count quiz-blocked '^State [0-9]+:' 102
assert_count quiz-blocked 'phase = "Completed"' 0
run_model quiz-missing-guard Quiz verification/tla/QuizMissingGuard.cfg PassingCompletion
grep -Fq 'phase = "Completed"' "$evidence/quiz-missing-guard.log" \
  || fail "quiz-missing-guard did not retain a completion counterexample."
run_model ownership Ownership verification/tla/Ownership.cfg
grep -Eq 'readers = .*"reader1".*"reader2"' "$evidence/ownership.dump" \
  || fail "The ownership model did not reach two concurrent readers."
grep -Fq 'writer = "writer"' "$evidence/ownership.dump" \
  || fail "The ownership model did not reach a mutable borrow."
grep -Fq 'releasedBy = "store"' "$evidence/ownership.dump" \
  || fail "The ownership model did not reach cleanup after take."
echo "ownership: two readers, a mutable borrow, and new-owner cleanup are reachable." \
  | tee -a "$evidence/summary.txt"
run_model tasks Tasks verification/tla/Tasks.cfg
run_model tasks-live Tasks verification/tla/TasksLive.cfg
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

run_model async-group AsyncGroup verification/tla/AsyncGroup.cfg
assert_reachable async-group "an Err result with a sibling still running" \
  'stage = "Body"' 'a [|]-> "Err"' 'b [|]-> "Running"' 'failure = "none"'
assert_reachable async-group "an automatic group that handles both errors" \
  'written = FALSE' 'stage = "Exited"' 'a [|]-> "Err", b [|]-> "Err"' \
  'a [|]-> "Observed", b [|]-> "Observed"' 'failure = "none"'
assert_reachable async-group "a propagated error that cancels a sibling" \
  'written = FALSE' 'stage = "Exited"' 'cause = "propagated"' \
  'failure = "a"' 'b [|]-> "Cancelled"'
assert_reachable async-group "a discarded error reported after its sibling succeeds" \
  'written = FALSE' 'stage = "Exited"' 'cause = "unobserved"' 'failure = "a"' \
  'a [|]-> "Dropped"' 'b [|]-> "Ok"'
assert_reachable async-group "a spawn failure that cancels an async sibling" \
  'stage = "Exited"' 'cause = "spawn"' 'a [|]-> "async", b [|]-> "spawn"' \
  'a [|]-> "Cancelled"'
run_model async-group-live AsyncGroup verification/tla/AsyncGroupLive.cfg
run_defect async-group-err-cancels AsyncGroup err-cancels CancellationHasCause
run_defect async-group-early-release AsyncGroup early-release OwnersOutliveTasks
run_defect async-group-lost-error AsyncGroup lost-error NoSilentError

run_model async-wait AsyncWait verification/tla/AsyncWait.cfg
assert_reachable async-wait "an event before the task gives up its worker" \
  'pause = "Registered"' 'winner = <<"io", "unused", "unused">>' 'cancel = FALSE'
assert_reachable async-wait "a late event after the second wait starts" \
  'pause = "Waiting"' 'winner = <<"timer", "pending", "unused">>' '<<1, "io">>'
assert_reachable async-wait "cancellation during a pause" \
  'pause = "Waiting"' 'winner = <<"cancel", "unused", "unused">>'
assert_reachable async-wait "cleanup that waits for the host off its worker" \
  'mode = "Cleanup"' 'pause = "Waiting"' 'runners = [{][}]' 'cancel = TRUE'
assert_reachable async-wait "a late event after a cancelled task is released" \
  'frame = "Released"' 'outcome = "Cancelled"' 'winner = <<"cancel"' '<<1, "io">>'
run_model async-wait-live AsyncWait verification/tla/AsyncWaitLive.cfg
run_defect async-wait-lost-wake AsyncWait lost-wake NoLostWake
run_defect async-wait-double-resume AsyncWait wake-running OneWorkerPerTask
run_defect async-wait-early-release AsyncWait early-release ReleaseAfterCompletion
echo "PASS: finite safety, seeded defects, reachability, and fair progress." \
  | tee -a "$evidence/summary.txt"
echo "Evidence: $evidence"
