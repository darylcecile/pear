# CLI and benchmark verification

## Commands

The CLI is in `crates/pear-cli`. `check_file` runs parse, module loading,
semantic checks and model verification. `run` and `compile` use that result.
The backend never receives a failed required proof.
`check` does not call the backend.
The formatter only parses. It can format semantically invalid source.

`check`, `expand`, `test`, `lint`, and `fmt` select `.pr` files in the current directory when
no path is given. Selection is nonrecursive and sorted. `run` and `compile`
select `main.pr`, or require one unambiguous source file.

`pear expand examples/web/main.pr --json` must show calls to both controller
methods. `crates/pear-cli/tests/macros.rs` changes an imported template and
checks the new behavior and reuse of the original handler.
`pear run examples/cli.pr -- 20 -3 25` must print `42`.
`pear test examples/testing --json` must report two passes.
Adding `examples/failing-tests` must add an assertion failure and return 4.
Only annotations resolved to `std.testing.test` select functions.

Diagnostics come from `Diagnostic::to_json` and `Diagnostic::render`.
A compile result has `artifact` with `format_version` 2, `path`, `target` and
`llvm_ir`. It has no `generated_c`. Check that `llvm_ir` names an existing file.
Proof status is not a diagnostic string. JSON has a separate `proofs` array.
Exit codes are 0 success, 1 rejected source or failed formatting check,
2 usage error, 3 tool or I/O failure, and 4 a failed executed program.
Normal `pear run` completion passes through a `std.cli.set_exit_code` status.
Check `execution.runtime_failed` in JSON to distinguish the two cases.

The CLI first asks the verifier cache for reusable checked output.
The checker must actually skip a query before reporting reuse.
The verifier loads reusable proofs and computes invalidated proofs.
Fingerprint comparison alone is not evidence of skipped work.

The module loader provides bundled Pear sources before cache preparation.
Their bodies participate in checking, code generation, and dependency queries.
The installed-binary test copies the CLI to a project-local isolated directory,
runs it from there without a `stdlib` directory, and checks String and module
wrapper output and materialized names. It retains `packaged-stdlib.json`.

## Acceptance

Run `bash .groundwork/scripts/check-cli.sh` with the LLVM toolchain available.
Set `PEAR_WASM_HOST` to an executable that accepts the Wasm module path.
The default host is `wasmtime`. Missing host support is a failed capability,
not a silently skipped target.

The manifest test drives each case in a new process from the repository root.
It checks exact output, diagnostic categories and specified fields, proof
status, state counts, reachability and counterexample scores.
The formatter test uses a copy and does not change the example.
The original source, command, output and assertions are saved in
`acceptance.json`. Backend results are saved in `backends.json`.

Dedicated tests cover proof gates, diagnostic text/JSON parity, the bounded
search limit and one-line proof invalidation. Runtime task-overlap and cleanup
observations belong to the runtime checks. Console output alone does not
establish them.

The proof-preserving edit journey changes `passed` from `>=80` to `>=81`.
It checks newly parsed caller NodeIds, canonical symbols and types.
The unchanged caller must reuse its checked body and type.
The model must still prove the `>=80` invariant.
Cached ORC and native executions must change the score80 result from true to
false. The driver saves `incremental-execution.json`.

## Benchmarks

Run `bash .groundwork/scripts/check-benchmarks.sh`.
The Rust harness executes five independent samples. It saves actual output,
all measured durations, the before/after source and query keys.
See [the benchmark method](../../benchmarks/README.md).

The process measurement uses `pear --version` and is labelled startup.
The ORC execution measurement comes from the backend timer around generated
code. It includes lazy compilation. No command duration substitutes for that
execution timer. Clean and edited checks use the same source path and cache.
The edit must reuse the caller type check and repeat the dependent model.

The native compilation cases start a fresh CLI process for every cold,
unchanged and edited build. Hello and a generated 32-function workload each
get an isolated cache per sample, reused for the next two phases. Timings
include checks and linking; executable runs are outside the timer. Each run
must print the expected original or edited output. The report retains all
durations, executable sizes and source revisions. Compare release-built
compiler binaries with `PEAR_BIN` as described in the benchmark method; do not
infer a cold-build improvement from warm-cache timings.

`regex.log` records a separate optimized native matcher benchmark. It compares
scalar and SIMD prefix searches on the same inputs. Apple Silicon must
use NEON. x86_64 uses SSE2.
It also runs a separate scalar-only build to check the portable fallback.
The general state-machine cases have no prefix to accelerate. The capture
case includes the time to make, check and release the result. Check that every
search returns the expected answer. Do not use a fixed speed ratio as a gate.

These checks declare assertions. Their existence does not establish a pass.
Read the retained Groundwork run and actual evidence before claiming success.

## Recording

`pear run source.pr --record recording.json` passes `BuildOptions.record_path`
to the backend. It does not set a process environment variable.
The CLI adds `.json` if the supplied name does not end with `.json`.
The runtime owns capture on the program context.
It records actual effect calls, not expected fixture data.
The terminal recorder finalizer runs global destructors before it saves and
closes the recording. Final write failures remain observable before context
destruction.

`crates/pear-cli/tests/recording.rs` exercises the complete Files effect,
successful reads, real FileError results, concurrent reads and destructor
effects. It changes or removes live data, then runs Replay in a new process.
The same saved values and errors must return without repeated side effects.
It also checks recording-open failure, final-save failure, and the proof gate.
Run these tests with `cargo test -p pear-cli --test recording`.

Read the actual recording JSON and captured CLI results before claiming
support. Opaque resource values must report an unsupported capability.

The unreleased v1 recording contract requires canonical error names.
Valid recorded domain errors remain catchable. A missing call or provider,
malformed recording or invalid typed result is a context failure before
user `try`/`match` handling. The original `replay-missing` source stays unchanged;
its manifest outcome is now a runtime failure.
Focused CLI tests retain unchanged live files and empty user output across
both `try` and `match` miss paths.
They reject short error names. They also check that a root custom-effect call
without a provider fails with P301 before any program runs.
Capture retains canonical nominal names and complete `fields` objects.
The actual captured FileError message must equal the message printed by the
live program, then remain unchanged when Replay runs after file changes.

The task Replay boundary test uses both generated ORC and native code.
A child Replay miss must remain a context failure across `await` and implicit
scope joining. It must not become a FileError or a custom ReadError.
The parent must not execute an error arm with a fabricated value.
A real recorded custom ReadError remains catchable with its original code.
The driver retains sources, recordings and both execution results in
`task-replay-boundaries.json`.
