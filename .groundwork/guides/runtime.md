# Runtime verification and durable decisions

## Ownership and tasks

The implementation is `runtime/pear_runtime.c`. It includes `pear_regex.c`,
`pear_captures.c`, `pear_process.c`, `pear_cli.c`, `pear_batch.c`,
`pear_packed.c`, `pear_task.c`, `pear_wait.c` and `pear_std.c` (which includes
`pear_document.c`).
The public ABI is `runtime/pear_runtime.h`.
The foundation owns ABI declarations.
The compiler calls native functions. There is no source interpreter.

Frames keep deterministic reverse-order owner lists. They do not trace values.
Each context may cache one empty frame after releasing its owners and spill array.
`pear_frame_take` detaches an owner before transfer.
The consuming object, sequence, map, field, index, result, and assignment APIs
preserve the moved value. Their error paths release transferred inputs.

`pear_clone` rejects recursive destructor-bearing and linear values.
`pear_with` is an explicit independent construction, not an implicit copy.
It permits a new destructor-bearing object but rejects shared resource fields.
Result, field, and index take operations leave drop-safe empty storage.
Task await copies a copyable result. It moves a linear result once.

A `spawn` or `thread` task outside an `async` call uses a POSIX thread.
An `async` task runs on the scheduler pool. See the [async guide](async.md).
A lock belongs to a task context, not to a thread.
A scope owns its task records until it joins every child.
Read-only copyable inputs use snapshots. Linear read-only inputs remain loans.
The checker must enforce each loan's lifetime until the child joins.
An explicit await can establish that join before the enclosing scope ends.
Task providers share Replay cursors safely.
The first `spawn`, `thread` or body failure retains payload identity internally.
An `async` task's Err stays in its outcome and does not cancel the group.
Later failures cannot replace its cause.
A body Err reaches `pear_scope_fail` before the join.
Spawning into a failed group does not execute the new task.

`runtime/pear_wait.c` owns the native waits and non-blocking checks for `async`
tasks. `print`, `log`, `std.stream` calls and `std.cli.write_stdout` and
`write_stderr` run on a helper thread there. The shared output mutex keeps the
bytes of each write together. `runtime/tests/waits.c` checks the waits. Run only
these checks with the `--async-waits` option of an async native test driver.

Cancellation is cooperative, not forced.
Sleep checks at 10 ms intervals. Runtime calls and compiler loop checks
are cancellation points. DNS and host calls can delay completion.
Destructors still run during error cleanup.

Task context faults are separate from typed outcomes.
`task_run` stores no fabricated `Err(ConcurrencyError)`.
`pear_await`, `pear_await_take`, and `pear_scope_leave` propagate a child's
fatal context message before user typed error handling.
Scope exit still joins all children before it returns.
Groups record the first domain payload or fatal message under their mutex.
That cause is installed before cancellation becomes visible.
A cooperative cancellation marker can be cleared during scope cleanup when
the group already holds its original domain error.
That error keeps its payload identity.
A genuine runtime fault is never cleared as cooperative cancellation.

These choices implement the shared
[architecture contract](architecture.md#runtime-abi).
They prevent the observed duplicate-destructor failures caused by treating a
Result extraction or a taken constructor argument as a deep copy.
Internal identity reference counts are not a tracing collector.

## Libraries and platforms

For data pipelines, run `runtime-native`, `runtime-wasm`, `runtime-metadata`
and `backend-tests`. The native driver checks page sharing and detachment,
stale cursors, allocation failures, partial output and synchronous worker
cleanup. The stdlib suite exercises the compiled wrappers. Only scalar pages
and immutable byte storage are shared by slices. A document cursor owns no
pointer. Batch workers read a `List[Bytes]` only until the synchronous call
joins the batch; they cannot capture owners or access globals. This is a
separate contract from `spawn`. See `examples/price_pipeline.pr` for the
native JSON-lines journey and `docs/performance.md` for expected output.

`stdlib/std/*.pr` owns the public module declarations and function bodies.
`stdlib/prelude.pr` owns the public String prototype methods.
`crates/pear-runtime/src/lib.rs` embeds these sources and describes only typed
internal operations and core builtins.
`docs/standard-library.md` specifies arguments, units, errors, and platform limits.
Public Pear functions call the real runtime implementation through internal
operations or the Files effect. The backend source-library tests exercise
these compiled wrappers; native C tests alone do not verify that layer.
The native driver uses a private pseudo-terminal to check `std.terminal`
dimensions, input, UTF-8 errors, settings restoration and flushed output.
Run `pear run examples/ui/terminal.pr` and press `aaq`. Expect `Count: 2`.

For `std.desktop`, run `bash .groundwork/scripts/check-desktop.sh`.
On Linux, install GTK 3 development files, pkg-config, Xvfb and xauth.
The driver exercises native events, invalid IDs and values, update suppression,
window closure and deferred cleanup under ASan and UBSan.
On macOS the check builds the AppKit bridge. Test the window in a graphical
session on both platforms: run `examples/ui/desktop.pr` with `pear run` and
as a native executable. Press Add twice, change the step, pause, edit the name,
select a unit and close the window. Check that focus stays on the active control.
The WASI checks require explicit capability errors for unavailable operations.

Filesystem tests use files under the driver's private working directory.
Network tests use local listening sockets bound to loopback.
`crates/pear-backend/tests/support/web.rs` runs the compiled controller
through six TCP connections. Check status, byte counts, bodies and shutdown.
`support/cli.rs` checks argument order and isolation on real targets.
The CLI tests in `crates/pear-cli/tests/cli.rs` keep a pipe open until they
observe the first output, then check line endings and status on all targets.
They also run the test adapter through ORC and native code. The runtime driver
checks buffered byte/line reads, malformed replies, handle reuse and bounded
frame storage. See [the native boundary](../decisions/cli-native.md).
For [child processes](../../docs/cli-programs.md#run-a-child-process),
check literal arguments, concurrent output drains, nonzero status, timeout,
output limits and cleanup. Check that a child cannot inherit unrelated
descriptors, even when the parent closes standard streams. Darwin uses
close-by-default spawning. Linux uses close-from file actions.
The compiled library journey checks a spawned
call with default arguments and an explicit shell pipeline. WASI must
return a capability error without starting a command.
Use the [regular expression guide](../../docs/regex.md) to compare accelerated
and scalar matching. Check the same patterns and input on both paths.
Check group participation, scalar positions and the copied-text limit.
Keep all runtime sources, including `pear_scalar.h`, `pear_unicode.c` and
`pear_categories.inc`, in the installed toolkit and the backend cache key. Regenerate the category
index with `python3 scripts/generate-regex-unicode.py` using Unicode 15.0.0.
Crypto vectors exercise OpenSSL SHA-256 and RFC 4231 HMAC.

Native C requires GCC or Clang, libcurl, OpenSSL, libm, and POSIX threads.
The test driver links `-lcurl -lcrypto -lm -pthread`.
The wasm driver uses `PEAR_CLANG`, `PEAR_WASM_LD`, `PEAR_WASI_SYSROOT`, and
`PEAR_WASMTIME`, or the confirmed local backend tool locations.
Unsupported wasm OS operations return capability errors.
WASI Replay can read a saved recording from a host-preopened directory.
The wasm check gives Wasmtime a private directory with `--dir`. It reads a saved
recording there while timers, a lock and joins are active.
Live Files operations and recording capture remain unsupported.
Pure runtime operations execute in an actual Wasmtime process.

The [Apple Silicon journey](releases.md#journey) runs ASan and UBSan.
Check large integer and Float comparisons without assuming extended
precision for `long double`.
The native driver runs ASan, UBSan, LSan, and a separate TSan execution on
Linux and macOS. The Linux suppression covers the host libp11-kit constructor's
29-byte locale allocation. The macOS suppressions match Apple's libcurl proxy
discovery and font cache frames. Standalone libcurl and AppKit/CoreText programs
reproduce the allocations after releasing owned objects. The suppressions do
not match Pear code.
The sanitizer log records the suppression count.
TSan checks the real overlap, lock, provider, and shared-read journeys.
It supplements the explicit synchronization and join assertions.
When testing across the Rust scheduler boundary, set `PEAR_TSAN_CLANG` to a
Clang matching rustc's LLVM version and use a nightly Rust toolchain with
`rust-src`. This builds a separate TSan-instrumented scheduler and standard
library and links them with Clang's TSan runtime. Otherwise TSan can report
races across synchronization it cannot see in the ordinary Rust archive.
This option does not change the compiler for the other sanitizer or gcov runs.

## Record and Replay

`pear_record_begin` starts a context-owned writer.
It appends `.json` when needed.
`pear_effect_call` records actual effect outcomes under a dedicated recording
mutex. Recording I/O does not hold the shared context lock.
The format is UTF-8 JSON with `version:1` and a `calls` array.
Each call has `effect`, `operation`, `arguments`, and exactly one Ok or Err result.
Canonical class names and complete fields are written.
The legacy message-only error shape requires the exact canonical class name.
Short labels are never resolved by nominal suffix matching.
`pear_effect_call_typed` accepts an immutable call-site `PearType` descriptor.
It checks live provider outcomes without cloning or replacing the owner.
It decodes Replay data into the declared concrete type before returning it.
Built-in Files calls use six trusted result descriptors.
An untyped custom call fails closed.
Mismatches, missing providers, and Replay misses fail the context, not a fabricated
typed Result. Invalid owners are dropped once before user error handling.

Schemas describe numeric types, containers, exact nominal names and fields,
results, unions, and refinements. A Replay union must match exactly one member.
Refinement callbacks execute outside Replay and recording locks.
Shape validation precedes construction and attachment of user destructors.
Arrays represent lists, tuples, or sets according to the schema.
Bytes use `$bytes` arrays. Non-string maps use `$map` key/value pairs.
String maps use JSON objects, except a single `$map` key uses the pair form.
Objects use canonical `type` and `fields` members.
Opaque resources, functions, and tasks cannot be recorded or replayed.
See the standard-library reference for exact JSON shapes.

`builtin_bounds()` publishes numeric, ordered, and copyable requirements.
`FunctionType.call_contracts` carries those requirements through first-class
function values, including collection shape and task scope requirements.

`pear_record_end` is a terminal program finalizer.
It requires all task scopes to have joined.
It drains global destructors while recording remains active.
It then flushes and closes the recording.
The context remains alive so the backend can report a final save error.
Repeated finalization does not repeat destructors.
Finalization without a recording still drains globals.

Captured Files operations include read, write, exists, list, remove, and mkdir.
Opaque resource serialization fails explicitly.
Capture does not mutate process environment variables.
Replay consumes the next exact unused match under a resource lock.
Set and map arguments compare by value, not insertion order.
A miss never falls back to live I/O.
The capture tests delete the original file before replaying its saved result.
They also verify that replayed writes do not create files.

## Checks

Use the real darylcecile/groundwork engine:

```sh
groundwork trace status
groundwork view guide runtime
groundwork verify runtime-native runtime-metadata runtime-wasm --fresh
groundwork view report RUN_ID
```

If Groundwork is not on PATH, use the verified session-local command:

```sh
node /path/to/groundwork/skills/verify-work/verify.mjs verify runtime-native runtime-metadata runtime-wasm --fresh
```

`runtime-native` builds and runs the C tests three times.
The first execution uses memory and undefined-behavior sanitizers.
It stops on the first undefined-behavior report.
The second execution uses ThreadSanitizer.
The third execution collects C coverage. Linux uses GCC and GNU gcov.
macOS uses Homebrew LLVM 23 or newer, `llvm-cov gcov`, and `openssl@3`.
Apple Clang does not support LeakSanitizer at the required setting.
Both platforms need Node.js, Cargo, libcurl, and GNU `timeout`.
On macOS, install Homebrew coreutils.
The driver first builds the runtime without `PEAR_ASYNC` and runs `--tasks`.
This build does not link the scheduler.
The driver then builds `pear-ui-host` and `pear-scheduler` with Cargo. The three
main builds enable `PEAR_UI` and `PEAR_ASYNC` and link both real libraries.
They use `PEAR_WORKERS=1`. ThreadSanitizer also runs `--async-tasks` with four
workers. The C driver does not instrument the Rust libraries. The UI tests use
headless windows.

The driver runs each invocation in a new `.groundwork/cache/runtime-check-ID`.
It copies full build, test, sanitizer, and coverage evidence to Groundwork.
Build logs include actual compiler versions, quoted commands, and exit statuses.
`runtime-coverage.mjs` measures every `runtime/*.c` file and
`runtime/ui/bindings.c`. The total and each measured file must reach 95 percent
line coverage. The driver saves the raw gcov report for the current platform
and writes the same `coverage.json` and `report.txt` on both platforms.
Branch and function coverage are reported, not mislabeled as line coverage.

`runtime-metadata` runs only `cargo test -p pear-runtime`.
Set `LLVM_COV` and `LLVM_PROFDATA` to tools matching rustc.
Tests are outside `src`, so test code does not inflate implementation coverage.
The gate requires 95 percent Rust metadata line coverage separately from C.
The workspace-wide Rust coverage worker owns the combined compiler report.

`runtime-wasm` compiles both the actual runtime and the capability test with
Clang, links with wasm-ld, and executes the result with Wasmtime.
The check asserts real arithmetic and string results.
It also asserts timer overlap, locks, joins, saved Replay and explicit
capability errors for unsupported OS operations.
