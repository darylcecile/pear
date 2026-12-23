# Compiler foundation

- Status: superseded before verification by
  [Rust compiler foundation](rust-compiler-foundation.md).
- Reason: the user requires a Rust compiler and rejected Python for compiler
  speed. The Python implementation files were removed. This record preserves
  decision history only. It is not the active architecture.
- Source: README sections 01–12 and the frozen original request.

## Decision

Use Python 3.12 for the compiler host. Use immutable syntax nodes and checked
side tables as the common input to all backends. Lower checked code to C11 and
then to LLVM with Clang. Use the same lowering for native, LLVM ORC, and
WebAssembly output. Target programs use the C ownership runtime, not Python.

Use llvmlite 0.46 (LLVM 20) for ORC. Register the entry function and lazily resolve
user functions through `pear_call`. The resolver lowers and links one function
on its first executed call. ORC returns its native address. Retain each ORC
library handle until execution ends. Native and wasm modes statically register
the same generated functions. Never run user code during compilation.

Use opaque `PearValue *` owners across the ABI. They avoid aggregate-return ABI
differences between LLVM, host C, and wasm. Primitive boxing is a first-version
performance cost, not a safety claim. Values have unique owners; clones are
independent deep copies. Runtime frames are explicit cleanup lists. They do not
trace reachability and are not a garbage collector. The compiler determines
borrows, transfers, cleanup, and static dispatch.

## Why

The repository had no source, build, or tests. Python permits independent
compiler and tool work without a large bootstrap. C provides deterministic
memory cleanup, host APIs, and a portable target ABI. Clang handles native C ABI
lowering correctly. LLVM ORC is required by the proposal; native subprocess
execution, output precomputation, and AST interpretation are not substitutes.

Direct LLVM construction was considered. It adds ABI and runtime-layout work
without improving the language contract. Rust would provide useful host safety,
but does not remove target borrow checking, a native ABI, or LLVM provisioning.

## Consequences

- Require project-local Clang compatible with LLVM 20, wasm-ld, and a WASI
  sysroot. Do not install packages globally on the shared host.
- Clang/LLVM tools were absent from PATH at the architecture probe.
- The Python dependency manifest pins llvmlite's compatible minor series.
- Each backend must reject failed semantic checks and required proofs.
- Every generated path must clean owners on return, error, cancellation, and
  loop exit. Effects remain context-local and propagate to child tasks.
- Native task support needs real threads, cancellation, and joining. A wasm
  host without threads must report an unsupported capability; silently running
  concurrent tasks serially is not acceptable.
- Coverage of Python source does not measure C runtime coverage. Measure both
  and retain both results before claiming the whole implementation meets 95%.
- See [the shared contract](../guides/architecture.md) for subsystem boundaries,
  ABI rules, open proposal choices, and observable acceptance conditions.
