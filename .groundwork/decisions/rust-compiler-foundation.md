# Rust compiler foundation

- Status: accepted for implementation; backend execution not yet verified.
- Partly superseded: [direct LLVM lowering and async tasks](direct-llvm-async.md)
  replaces the C11 lowering. The remaining sections stay in effect.
- Supersedes: [initial compiler foundation](compiler-foundation.md).
- Source: user request for a fast Rust compiler, README sections 01–12, and
  the frozen original request.

## Decision

Implement the compiler, frontend, and tools in Rust. Use a Cargo workspace
with independent crates and a shared `pear-core` syntax and contract crate.
Do not use Python for compiler implementation.

Lower checked Pear to C11 and LLVM with Clang 20.1. Use the same lowering for
native, LLVM ORC, and wasm-ld output. Use LLVM's actual ORC C API through
`llvm-sys` 201 with `prefer-dynamic`. The installed LLVM 20.1 shared library
provides the native engine. `LLVM_SYS_201_PREFIX` points to the project/session
tool prefix. Compiler-side LLVM FFI is not Pear `unsafe` source syntax.

Implement function-granular lazy compilation with runtime `pear_call` and a
resolver. The first executed call lowers and links the requested function.
ORC returns its native address. Retain ORC resources until execution ends.
Native and wasm register the same generated functions statically. Do not
interpret user ASTs or precompute user output to simulate a backend.

Keep the C11 runtime's opaque `PearValue *` ABI. Unique owners and explicit
frame cleanup provide deterministic destruction. Frames are cleanup lists,
not reachability tracing or garbage collection. Deep clones do not share
writable storage. The semantic checker enforces source ownership and borrows.

## Dependencies and constraints

- `serde` / `serde_json` support stable diagnostics, recordings, and cache data.
- Backend-only `llvm-sys` 201 binds LLVM 20.1. Core and parser build without LLVM.
- Clang 20.1, wasm-ld 20.1, and llvm-config were provisioned locally by the
  coordinator. No global package installation is required.
- Host `/lib/x86_64-linux-gnu/libLLVM.so.20.1` is available.
- A WASI sysroot and a real wasm execution host still need verification.
- Rust coverage tools matching rustc's LLVM version differ from backend LLVM.
- C runtime coverage is a separate required measurement from Rust coverage.
- Native task support must use real concurrency; unsupported wasm host
  capabilities must fail explicitly rather than silently run serially.

## Consequences

Independent crates avoid edits to one global module file during parallel work.
Stable serialized AST nodes and process-local NodeIds permit common checks and
side tables. Source byte offsets differ from reported Unicode columns.

Primitive boxing and C-to-LLVM lowering are first-version performance costs.
Benchmarks must measure them. A later direct LLVM lowering can preserve the
same checked-program and runtime contracts.

See [the architecture guide](../guides/architecture.md) for the exact Rust
entry points, ABI rules, accepted syntax, and observable acceptance conditions.

## Backend integration amendment

Scalar mutable borrows need a stable destination cell. `pear_assign` replaces
the payload without replacing that cell, so writes through a `mut` parameter
reach the caller. It clones first and rejects frozen destinations unchanged.

Module globals are context-owned cells, not cloned function captures.
`pear_global_set` consumes an owner; `pear_global` borrows it;
`pear_global_take` removes and transfers it. This avoids implicit cloning of
resource handles during global initialization. Task contexts share global
cells, and the semantic checker must include global accesses in conflict
analysis. This amendment fixes a concrete code-generation integration gap.

Global aliases use `pear_global_borrow`, a non-owning slot. Cloning just to
represent an alias would change identity and run duplicate destructors.
Borrow-slot teardown does not drop the target, and take through a borrow slot
fails. The checker preserves the owner's lifetime across every alias use.

## Ownership and proof review corrections

Required model declarations, not only supplied proof records, determine the
execution gate. Every entry/import model needs its canonical proved record.
Provider statements and nominal/error types use explicit resolved identities.
The internal error union keeps the Named representation but uses unspellable
`$error-union` to avoid collisions with source classes named Union.

Implicit copy rejects recursive destructor-bearing/linear values. Consuming
constructors, installers, payload/field extraction, and task outcome transfer
preserve original identity. Borrowed closures/tasks loan noncopyable reads.
The checker publishes concrete linear-type metadata; runtime checks the same
policy. Explicit independent `with` construction remains distinct from an
implicit copy. Internal first-failure payload retention may use deterministic
reference counts, but never duplicate destructor-bearing payloads or trace
reachability.

Task and body failures compete under the same first-recorded-failure rule.
Body Err reaches the group before joining. Recorded group failure takes
precedence over a different pending await error. New work cannot start after
failure. Abstract TLA+ results do not establish these concrete ABI properties.

Recording capture uses an explicit run option and context-owned recorder.
Its terminal finalizer drains globals while capture is active, then reports
serialization/save errors before context destruction. No global environment
or file-descriptor mutation selects capture.

## Replay infrastructure faults and canonical payload identities

Typed Replay validation supersedes the earlier authored fixture assumption
that a missing recording entry can be caught as a FileError. Missing entries,
missing providers, malformed data, and type mismatches now fail the runtime
context before source try/match. Actual recorded declared errors remain
catchable. This preserves the proposal's error/no-live-fallback requirement
without manufacturing an undeclared error for arbitrary effects.

An earlier foundation decision proposed retaining a narrowly scoped legacy
`FileError` label. The coordinator explicitly superseded that proposal:
version-1 error identities are canonical-only, including `std.files.FileError`.
Replay must not normalize short labels or apply suffix fallbacks. This is a
prerelease recording-format correction, not removal of a README guarantee.
The CLI owner is authorized to migrate both the short-label fixtures and the
replay-missing expected fatal outcome. Historical acceptance remains historical
until the migrated cases execute against the final decoder.
