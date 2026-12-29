# Rust lowering through Clang and function-granular ORC

- Status: C lowering superseded by
  [direct LLVM lowering and async tasks](direct-llvm-async.md). The execution
  modes, gates, tool discovery and ownership rules below remain in effect.
- Scope: `crates/pear-backend`, all three execution modes.
- Source: the architecture contract and backend task 008.

## Decision

Lower the already-checked AST into C functions with the fixed Pear runtime ABI.
Use Clang 20 to produce actual LLVM IR. Native output registers all function
addresses. WASI output compiles actual wasm32 objects and calls wasm-ld directly.
ORC compiles the runtime and entry initially. A runtime resolver sends exactly
one requested function to Clang and LLVM ORC on first call.

Do not use a generic AST evaluator, interpreter fallback or prerecorded outputs.
Keep type, ownership and proof gates in the public backend entry points.

## Reason

The ABI provides checked scalar operations, deterministic frames and ownership
operations that must behave alike in native, ORC and wasm32 code. Clang handles
platform ABI details without duplicating them in the Pear compiler. Direct
wasm-ld invocation prevents target-specific Clang linker selection from ignoring
the configured `PEAR_WASM_LD` path.

## Consequences

- LLVM 20, Clang 20, native runtime libraries and a WASI sysroot are real tools,
  not optional mocks.
- First-call compilation contributes to execution time, not startup time.
- ORC serializes materialization while generated functions and task bodies can
  execute concurrently. The engine outlives runtime contexts and task joins.
- Each lexical block owns a cleanup frame. Every generated exit must restore
  providers and join tasks before dropping borrowed values.
- Generated C and LLVM IR are retained for compile artifacts. JIT scratch data
  uses a unique cache subdirectory and is removed after engine shutdown.
- Content-addressed per-function LLVM-IR and AOT object artifacts persist under
  the selected cache directory. Actual cache hits skip Clang. Keys include
  generated checked C, verifier code dependency fingerprints, target/options,
  compiler identity, and runtime/header bytes. ORC still materializes native
  code on demand in each engine; this is not a persistent JIT machine-code cache.
- Context-owned output streams avoid process-global descriptor redirection.
  Capture finalization runs global destructors before recorder close and before
  the final exit/error gate.
- Owned runtime operations preserve identity through Result extraction,
  constructors, aggregates, closures and task outcomes. A scope receives a
  pending body Err before join; the first group failure wins.

## Verification

See `.groundwork/guides/backends.md` and the `backend-tests` check.
