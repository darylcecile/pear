# LLVM backends

Pear uses one checked syntax tree for all targets. The backend rejects semantic
errors and required proofs that are not proved. It does not parse the source
again. It does not interpret user functions.

The Rust backend builds LLVM IR for each function directly. It does not generate
C for Pear code. Clang 20 compiles the C runtime and links native executables.
WebAssembly output contains wasm32 objects linked by `wasm-ld`.

## Run

```sh
pear run fibonacci.pr
```

`run` creates an LLVM ORC LLJIT engine. It compiles the runtime and script entry
first. The runtime resolver compiles each user function on its first call.
Unused functions do not enter LLVM. Each direct call site then keeps the
address in an atomic pointer. Calls through values, effects, `async` and `spawn`
stay dynamic. A mutex protects materialization. The engine retains code until all task groups join and the runtime context closes.
Output streams belong to that context. The JIT does not redirect the host
process's stdout or stderr.
When a program imports `std.terminal` and standard output is a terminal,
`pear run` shows prompts immediately. Programs importing `std.cli` also
stream output to pipes. `--json` still captures program output.

Use `pear run main.pr -- arg` for [program arguments](cli-programs.md).
Native and WASI commands take arguments directly. Each execution has its own
UTF-8 arguments. The program name is not in the list.
For a [listening service](services.md), use a native executable. It can
print the address before it stops. WASI does not supply sockets.

Public standard functions and String methods compile from the bundled Pear
sources. Direct calls and first-class values use their compiled definitions.
The compiler does not replace a public wrapper with a runtime builtin.
Declaration-only modules need no executable initializer.

Bundled modules declare [runtime bindings](macros.md#runtime-bindings).
The compiler maps their internal `pear.runtime.*` names to native operations.
A primitive used as a value gets a compiled dispatch function.
This keeps its identity separate from a public wrapper with the same purpose.
Core builtin values use the exact runtime signature table.
Effect callable values use compiled dispatch functions, so aliases keep their
provider and typed-result checks.

The compiler resolves private JSON cursor reads, builder operations, map
lookup and insertion, list append, membership, packed reads, byte slicing and
UTF-8 decoding to checked runtime helpers. Dynamic dispatch calls the same
helpers. Their symbols keep the required runtime services reachable. Direct
calls still check cancellation, types, resource identity and mutation rights.

Result forwarding is separate. An audited primitive must produce a fresh
owned Result. The entire wrapper must be a single `try` that passes its
read-only parameters unchanged, with matching parameter, success and error
types. JSON value operations, checked integer conversions, String splitting
and repetition can also forward Results while retaining ordinary dispatch.
The compiler checks for fatal faults and releases temporary arguments.
For example, `json.int_at` needs no frame, but `json.item_at` still tracks
its boxed index. Mutating operations such as `builder.append` do not use
Result forwarding.

Startup time includes tool discovery, lowering, runtime compilation and entry
compilation. Execution time starts at the generated entry call. It includes
lazy function compilation and final cleanup. It is not process startup time.

## Compile

```sh
pear compile fibonacci.pr -o fibonacci
./fibonacci
pear compile fibonacci.pr --target wasm -o fibonacci.wasm
wasmtime fibonacci.wasm
```

With `--json`, the `artifact` object has these fields:

| Field | Meaning |
| --- | --- |
| `format_version` | `2` |
| `path` | The executable or WebAssembly module |
| `target` | The target of the build |
| `llvm_ir` | The LLVM IR for the program, in a file named `program.ll` |

Version 1 also had `generated_c`. Version 2 does not have it because Pear no
longer generates C. A tool that reads `generated_c` must use `llvm_ir` instead.

Wasm output is a WASI Preview 1 command. WASI provides console output. The
backend invokes `wasm-ld` directly. A successful link is not an execution test.
Use a real WASI host to test the command.

Compiled output leaves out code that the program cannot reach. Starting at the
script entry, the compiler keeps each function whose name or symbol appears in a
kept function. If a kept function names a class, all methods of that class stay,
because an effect can call them by name. The same names select the runtime
services to link. A program that never uses `std.net` or `std.crypto` does not
load libcurl or libcrypto when it starts. The JIT keeps the complete runtime and
compiles functions on their first call.

Native runtime linking needs pthreads, libm, libcurl and OpenSSL libcrypto.
All of them must be installed to compile, even if the program uses none of them.
A program that contains an `async` call also needs the task scheduler library.
The release bundle includes it. In a source checkout, build it with the compiler:

```sh
cargo build --locked -p pear-cli -p pear-scheduler
```

Add `--release` for a release build. Use the same profile for both packages.
A debug compiler does not use a release scheduler.

A native executable includes the scheduler. Other programs do not link it.

Wasm runtime capability errors report services that its host cannot provide.
They must not return simulated success.

## Tools

Use LLVM 20 tools and the `llvm-sys` 201 build configuration. Set
`LLVM_SYS_201_PREFIX` before building the Rust compiler when LLVM is not on
`PATH`. A dynamic LLVM installation must also be visible to the host loader.

Native and JIT programs that import `std.ui` link the UI host library.
The release bundle includes it. In a source checkout, build it once:

```sh
cargo build --release -p pear-ui-host --locked
```

`std.ui` does not use GTK. A window needs a display and a graphics driver.
A headless window needs no display. `ui.screenshot` still needs a graphics
adapter. `std.ui` has no WebAssembly version.

Only native and JIT programs that import `std.desktop` need desktop tools.
On Linux, install `pkg-config` and the GTK 3 development files
(`libgtk-3-dev` on Ubuntu). On macOS, use AppKit from the system SDK.
Run the program in a graphical session. Without a display, `open` fails
with `DesktopError`. A source check does not require a display or GTK.

On Apple Silicon, install the Xcode Command Line Tools and run:

```sh
brew install llvm@20 openssl@3
export LLVM_SYS_201_PREFIX="$(brew --prefix llvm@20)"
```

The export is for Cargo builds. The installed CLI finds Homebrew's
versioned tools before Apple Clang on `PATH`. It uses the macOS SDK,
system libcurl and Homebrew OpenSSL 3. An explicit tool setting below
takes priority. Install `lld@20` for WebAssembly.

| Variable | Meaning |
| --- | --- |
| `PEAR_CLANG` | Clang 20 executable for the C runtime and native links. Pear checks Homebrew `llvm@20` on macOS, then `clang-20` or `clang` on `PATH`. |
| `PEAR_LLVM_LIBRARY` | LLVM 20 shared library. The default comes from `llvm-config --link-shared --libfiles`. |
| `PEAR_LLVM_CONFIG` | Optional `llvm-config` executable override. |
| `PEAR_WASM_LD` | Wasm linker. Pear checks Homebrew `lld@20` on macOS, then `wasm-ld-20` or `wasm-ld` on `PATH`. |
| `PEAR_WASI_SYSROOT` | WASI SDK sysroot with `lib/wasm32-wasi/libc.a`. |
| `PEAR_WASI_BUILTINS` | Optional wasm32 compiler-rt archive. By default, put `libclang_rt.builtins-wasm32.a` beside the WASI libc archive. |
| `PEAR_WASM_HOST` | Real WASI host used by backend tests. The default is `wasmtime`. |

Use a complete WASI SDK or install its sysroot and compiler-rt release
archives together. Check each archive against its release SHA-256 digest.
Do not use host C libraries for wasm32 output.

## Tasks

A call after `async` can pause and let another task use its worker thread.
The compiler makes a second, resumable version of a function only when the
function can pause and an `async` call can reach it. A normal call uses the
ordinary version. The two versions have the same ownership and error rules.

A paused task keeps its values in heap storage, not on a thread stack.
Native programs share a set of worker threads. A `spawn` or `thread` task that
starts outside an `async` call has its own operating system thread.
A WASI program has one worker. It can switch between tasks that wait, but it
does not run two calculations at the same time.

See [concurrent tasks](language.md#06-concurrent-tasks) for the language rules
and [the library limits](standard-library.md#concurrency) for each operation.

## Ownership and cleanup

Each generated lexical block has an ownership frame. Values leave that frame
only when ownership transfers. Loop bodies release their temporary values on
each iteration. Return, error, break and continue paths release active frames.
Task groups join before their borrowed values are released. Provider scopes
restore the previous provider after their owned values are released.
Each execution context can reuse one empty frame. Reuse happens only after
all drops finish. The context does not retain large spill arrays.

Integer arithmetic is always checked. `runtime/pear_scalar.h` handles the common
cases inline with overflow-checking builtins. All other cases go to the runtime,
which reports overflow and zero divisors. Generated code keeps `Bool`, `Int`,
`Nat` and `Float` locals unboxed, and calls known functions directly. These calls
still check for cancellation and earlier failures. Tuple assignment evaluates
all right-hand values before it changes a target. Methods use checker-selected
symbols. Closures call compiled functions with captured values.

An immediately matched `Ok` or `Err` with a scalar payload can stay unboxed
when its arms use simple variant bindings or wildcards. An immutable local
used only by one such match can also stay unboxed when initialized by an `if`
whose two branches construct scalar `Ok` and `Err` values from simple scalar
expressions. Payloads are evaluated once with normal checked arithmetic.
Escaping results, calls returning results and other patterns keep the boxed
runtime ABI.

An implicit copy cannot duplicate an object with an observable destructor.
Result extraction, owned constructor fields and task outcomes move the original
owner. Tasks borrow noncopyable read-only arguments until join. Closures keep
the same checked loans. The first recorded group failure wins. A body error
requests cancellation before the group joins.

## Structs and plain classes

Choose a [struct or class](language.md#03-structs-classes-and-prototypes)
for its field and ownership rules. You do not need to replace a plain class
with a struct to get direct storage.

For a small struct such as `Size`, the compiler can use the fields directly
instead of creating a runtime object. This optimization requires one to
four fields, each of type `Bool`, `Int`, `Nat` or `Float`.

A plain class can use the same optimization. The class must have no type
parameters or destructor. Its read-only constructor parameters must supply
all the fields. The constructor must have an empty body and no `fails` clause.

For a small local list literal of type `List[Size]`, the compiler can store
each element inline. This avoids a separate object for each `Size`.
Use `len`, indexing or a `for` loop to read the list.
If a function returns the list, Pear uses the boxed representation instead.

Other uses keep the boxed representation. For example, you can copy a
struct with a `String` field, but it needs a runtime object.
The runtime allocates the object and its field slots together.
The slots refer to field values. Those values can need separate storage.
Neither declaration guarantees stack storage, zero allocations or faster execution.
See the [value type decision](../.groundwork/decisions/value-types.md).

## Persistent artifacts

Pear stores per-function artifacts under `CACHE/llvm-artifacts`. ORC reuses
the checked LLVM bitcode (`.bc`). It still materializes machine code on demand in each
engine. Native and Wasm builds reuse object files (`.o`). A cache hit skips LLVM
code generation for that function. It does not skip the shared semantic or required-proof gate.

Cache keys include the lowered code, transitive code-query fingerprints,
target, optimization, debug settings, compiler and LLVM-library bytes, and
runtime source and ABI bytes. Changing a body or an ABI invalidates the affected
artifact. Compiler-byte changes invalidate even when its path and version stay
the same.

To keep repeated compiles fast, Pear retains SHA-256 digests of Clang, the LLVM
library and WASI libc under `CACHE/llvm-artifacts/tool-digests-v1`. A fresh
compiler process reuses a digest only when the resolved path, device, inode,
size, modification time and change time still match. Both timestamps include
nanoseconds. Same-size edits with a restored modification time still invalidate
the digest through the change time. Replacing a file or retargeting a symlink
also triggers a content check. Cold hashing reads in bounded chunks rather than
loading the entire LLVM library into memory.

Runtime sources are still read on each build. Their bytes and the tool digests
seed a reusable hash state before per-function cache lookup, preserving existing
artifact keys without rehashing that shared prefix for each function. Digest
records are published atomically so concurrent compiler processes cannot read
a partial write. An unreadable or malformed record is a build error; remove the
record named in the diagnostic, or clear `CACHE/llvm-artifacts`, to rebuild it.
As with compiled artifacts, keep this cache on a trusted local filesystem with
reliable change timestamps. It is not a toolchain authenticity check.

This fast path is automatic for `compile` and `run`; no daemon or new flag is
needed. Keep the same `--cache-dir` between invocations (default `.pear-cache`).
`--no-cache` disables proof-result caching, not backend artifacts.
Unchanged native/Wasm builds still lower the checked program and link the
executable; ORC still materializes machine code for each new engine. Cold builds
still compile the runtime and functions. Optimization levels, emitted code and
executable size are unchanged by digest reuse.

Lambda names use stable source spans, not process-local NodeIds.
Bundled module bodies participate in the same dependency graph.
String prototype queries use canonical names such as `String.replace`.
A body edit invalidates dependent caller artifacts without changing signatures.

## Record live effects

```sh
pear run application.pr --record session.json
```

Recording starts before the script. It records actual effect calls and results
in the version 1 Replay format. Task calls share the recorder. Finalization
joins tasks and runs global destructors before it saves the file. A capture
or save error fails the run. The backend rejects a recording path that would
overwrite a checked source file.

## Typed Replay boundaries

Recorded results are untrusted data. Each custom effect call supplies an
immutable descriptor from the checked result type. Descriptors include exact
canonical errors, class fields, generic field substitutions, and nested
containers. Replay decodes numbers and containers to the declared runtime
representation. Live providers use the same checks without copying their owners.
Refinements call compiled predicates. Decoded objects receive their destructor
only after validation succeeds.

Known typestate stages use the canonical machine object with `__stage` and
`__payload` fields. The payload descriptor comes from checked stage metadata.
A native predicate checks the exact stage label. A different stage or payload
type fails before user code can use the result.

Open stages and unresolved type variables fail closed. Replay cannot construct
opaque task, function, or resource handles. Missing calls, missing providers,
and invalid results are context failures, not fabricated domain errors.
Recorded canonical domain errors remain catchable.

WASI can read a Replay file from an explicitly preopened directory:

```sh
wasmtime --dir . application.wasm
```

This does not enable live Files operations or live effect capture on WASI.

## Verification

```sh
cargo test -p pear-backend
```

The tests require real Clang, LLVM, WASI and Wasmtime tools. Missing tools fail
the tests. They do not skip target tests. The Groundwork `backend-tests` check
runs this suite. The workspace coverage check measures this crate without
source exclusions and enforces line and region thresholds.

Source support does not establish runtime conformance. Use the saved
Groundwork report for observed results and remaining gaps.
