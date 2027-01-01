# Backend verification

Read `docs/backends.md` for tool configuration and ABI behavior. The bounded
decision is `.groundwork/decisions/direct-llvm-async.md`. It supersedes the C
lowering in `.groundwork/decisions/llvm-backends.md`.

## Check

Run `cargo test -p pear-backend`. Tests exercise the actual public APIs with
parser/checker/verifier output. They compare JIT and native behavior and execute
the Fibonacci wasm32 command with a real WASI host. The ORC test checks the
materialized function set; a declared unused function must not enter LLVM.
For a direct call to a function without a resume entry, ORC compiles the body first.
If a callback later needs the boxed entry, ORC compiles only that wrapper.
`orc_reuses_a_function_across_direct_and_callback_calls` checks both call
orders with one cache. It then repeats the first case with cached bitcode.

The headless UI test also links `std.desktop` and `std.gpu` together on macOS
and on Linux when `pkg-config --exists gtk+-3.0` succeeds. Install the GTK 3
development package on Linux to cover both the JIT loader and native linker.

Set `PEAR_BACKEND_EVIDENCE` to retain Fibonacci LLVM IR, WebAssembly
and measured output. The Groundwork driver sets it for the run's evidence.
Tool failure tests run in child processes so their environment overrides cannot
race another test.

The cache unit tests check that persisted tool digests skip rereading bytes and
invalidate on same-size writes with restored mtimes, file replacement and
symlink retargeting. Missing tools and malformed/unreadable digest records must
fail explicitly. Concurrent writers must publish the same complete digest.
The per-function cache holds checked bitcode (`.bc`) and objects (`.o`).
Existing compiler-byte and caller-body tests still require artifact misses
when the relevant content changes. Run the native compilation measurements in
the [CLI benchmark guide](cli.md#benchmarks) to compare complete fresh-process
build times and executable sizes.

`tests/stdlib.rs` executes all seven Pear source-library areas through ORC and
native code. Its OS fixtures are local files and loopback sockets. It checks
the materialized public functions, String methods, callable aliases and Files
provider dispatch. The WASI case executes source wrappers and requires explicit
capability errors for unavailable services.

The body-cache case changes checked module and String method bodies without
changing the installed source files. It reuses one artifact directory across
both revisions and all three targets. Caller code fingerprints and output must
change; signature fingerprints must stay equal. This exercises the backend's
checked-source boundary rather than a runtime-only builtin test.

The driver retains `stdlib-native.json`, `stdlib-wasi.json`, and
`stdlib-body-cache.json` beside the Fibonacci evidence. The native record
includes the actual checked source modules and materialized names.
It derives an inventory of exported function, method, and constructor bodies
from those parsed modules. Every entry must be observed; missing entries fail
the test. The record includes counts, complete exercised and unexecuted lists,
and bodyless declarations. This is entry accounting, not Pear line or branch
coverage. The native journey also asserts error propagation, HTTP GET/POST,
TCP data, collection mutation/iteration, clock operations, and secure-library
output compatibility through the public wrappers.

`beginner_prototypes_preserve_values_and_check_conversions_in_all_targets`
includes `examples/beginner_values.pr` in its executed source.
It checks every public prelude entry, non-mutating values, numeric limits and
conversion errors, empty string operations, Unicode scalar length, ASCII-only
case/trim semantics, and direct/static/aliased method calls.
ORC, native and WASI output must match.
The test saves `beginner-prototypes.json`. The all-library journey reuses these
calls when it accounts for the complete public executable-entry inventory.
Both records accept `GROUNDWORK_EVIDENCE_DIR`, so the workspace coverage run
retains them without a separate backend-suite execution.

`support/datetime.rs` includes and executes `examples/datetime_values.pr`.
Its DateTime test checks all public class/factory/prototype entries, real
Temporal source wrappers, and the private Pear arithmetic helper.
The three targets must agree on UTC components, leap/year rollover,
pre-epoch day boundaries, preserved milliseconds, signed arithmetic errors,
raw-value validation, and nonmutation.
The only clock assertion roundtrips one `datetime_now()` value without an
exact-time expectation.
`datetime-values.json` retains this evidence. The all-library inventory
includes the same date journey.

## Tools

Use LLVM20/Clang20 and native curl/OpenSSL development libraries. Set
`PEAR_WASI_SYSROOT`, `PEAR_WASI_BUILTINS` when needed, and `PEAR_WASM_HOST`.
The headless `std.ui` execution tests also build `pear-ui-host` with Cargo.
Use Rust 1.96 or newer. On Ubuntu, install `libfontconfig-dev` and
`fonts-dejavu-core`. No display or GPU is required.
The provisioned SDK is WASI SDK 27.0; the provisioned host is Wasmtime 52.0.1.
These release archives were obtained from their authoritative GitHub releases:

| Archive | SHA-256 |
| --- | --- |
| wasi-sysroot-27.0.tar.gz | 7110ac48f5d0b1f6ab67d57aecf52450540dddd790cafdc45f0fdfb429bdab84 |
| libclang_rt-27.0.tar.gz | 9e0f382110a3cf9196f02432c8f2e54d151515de36f9311c8c16073f6e6b16d3 |
| wasmtime-v52.0.1-x86_64-linux.tar.xz | d9ba28a44c5eef07c6ca9290264433087895a601aef48ba7ea37d92922fdca9b |
| wasmtime-v52.0.1-aarch64-macos.tar.xz | 3b4db97627b6f58737f9fda994a861a49a38044382eaf357625233361fa57ef3 |

The ignored `.groundwork/backend-tools` directory contains this session's
tools. It is not a portable product dependency. The product has no session
absolute paths.

## Coverage and limits

The workspace `workspace-coverage` check includes all backend implementation
files. It enforces at least 95 percent lines and regions. Do not turn an
unmeasured result into a coverage claim. The Rust LLVM coverage tools need to
match rustc's LLVM version, not the execution backend LLVM version.
For a backend-only diagnosis, run
`bash .groundwork/scripts/check-backend-coverage.sh` with `LLVM_COV` and
`LLVM_PROFDATA`. This keeps `coverage.json`, `annotated.txt` and `tests.jsonl`
under `.groundwork/backend-tools/coverage`. It does not replace the final
workspace coverage check.

Inspect saved output and generated artifacts. Record failures or missing
observations in task 008 until all requirements have evidence.
