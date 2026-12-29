# Pear architecture and shared contracts

## Active architecture

**Rust is the compiler and tooling language.** The initial Python proposal was
rejected by the user and superseded. The active rationale is
[Rust compiler foundation](../decisions/rust-compiler-foundation.md) and
[direct LLVM lowering and async tasks](../decisions/direct-llvm-async.md).
The original requirements remain unchanged.

The compiler uses a Cargo workspace. `pear-backend` lowers checked Pear code
directly to LLVM IR. Clang 20.1 compiles only the C ownership runtime and links
native executables. Native and WebAssembly builds use LLVM; `run` uses
LLVM ORC with function-granular lazy resolution. Do not use an interpreter or
precomputed output as a backend.

Shared source is ready in `crates/pear-core/src/`. This is a foundation, not a
claim that each represented feature works. `runtime/pear_runtime.h` fixes the
ABI; declarations are not implementation evidence.

## Parallel file ownership

| Owner | Files and crate |
| --- | --- |
| Foundation | `crates/pear-core/`, root `Cargo.toml`, `runtime/pear_runtime.h`, this guide, foundation decisions |
| Parser | `crates/pear-parser/` including lexer, parser, formatter and tests |
| Semantics | `crates/pear-checker/` including module resolution, semantic checks and tests |
| Runtime / stdlib | `runtime/pear_runtime.c`, more `runtime/*.c`, `crates/pear-runtime/`, `stdlib/` |
| Backend | `crates/pear-backend/` including lowering, LLVM ORC, native/wasm, tool discovery and tests |
| Task scheduler | `crates/pear-scheduler/`, `runtime/pear_scheduler.h`, `runtime/pear_task.{c,h}`, `runtime/pear_wait.c` |
| Verification / tools | `crates/pear-verifier/` including finite models, incremental queries, lint and tests |
| CLI / integration | `crates/pear-cli/`, benchmark harness, acceptance tests, CLI docs |
| Existing docs worker | `docs/language.md`, `docs/proposal-coverage.md`, `examples/`, `.groundwork/decisions/language-gaps.md` |
| Existing formal worker | `verification/tla/`, `.groundwork/scripts/check-tla.sh`, its own formal guide/catalogue |

The root workspace uses `members = ["crates/*"]`. New crates need no root
manifest edit. Use `pear-core.workspace = true`. For other internal crates,
use relative path dependencies, such as `pear-parser = { path = "../pear-parser" }`.
Each worker owns its crate manifest and uniquely named Groundwork fragments.
Do not change the frozen original plan or another worker's files.

## Build tools

```sh
cargo test -p pear-core
cargo test --workspace
```

Foundation coverage uses the coordinator's Rust-version-matched LLVM tools:

```sh
LLVM_COV=/path/to/llvm-cov LLVM_PROFDATA=/path/to/llvm-profdata \
  bash .groundwork/scripts/check-foundation-coverage.sh
```

This instruments every implementation file in `crates/pear-core/src` with no
source exclusions and enforces 95% line coverage. It reports region/function
coverage as well. Stable Rust does not report branch coverage here. This
foundation-only measurement does not establish workspace or C runtime coverage.
The Groundwork checks are `foundation-tests` and `foundation-coverage`.

Rust 1.100.1 and GCC 13 exist on the host. Foundation requires no LLVM install.
Shared dependencies are `serde`, `serde_json`, `sha2`, and
backend-only `llvm-sys` 201 with `prefer-dynamic`. Dependencies not used by a
crate are not compiled for it. Commit the workspace `Cargo.lock`.

Coordinator-provisioned backend environment:

```sh
export LLVM_SYS_201_PREFIX=/root/.copilot/session-state/11efd76956bf48cbbe3a6947dd2bb2b5/files/llvm/usr/lib/llvm-20
export PATH="$LLVM_SYS_201_PREFIX/bin:$PATH"
export LD_LIBRARY_PATH=/root/.copilot/session-state/11efd76956bf48cbbe3a6947dd2bb2b5/files/llvm/usr/lib/x86_64-linux-gnu
```

These are current local paths, not portable defaults. Backend discovery must
support `PEAR_CLANG`, `PEAR_LLVM_LIBRARY`, `PEAR_WASM_LD`, and
`PEAR_WASI_SYSROOT` overrides and normal PATH discovery. The host has
`/lib/x86_64-linux-gnu/libLLVM.so.20.1`. A WASI sysroot and executable wasm host
still need validation. Runtime native tests may use GCC. No global installs.
Rust coverage needs tools matching rustc, not necessarily backend LLVM20.

## Exact public Rust entry points

Implement these in each crate's public `lib.rs`; these are contracts, not stubs
in the foundation. Use `pear_core` types and `Vec<Diagnostic>` for user failures.

```rust
// pear_parser
pub fn parse(source: &SourceFile) -> Result<Program, Vec<Diagnostic>>;
pub fn format(source: &SourceFile) -> Result<String, Vec<Diagnostic>>;

// pear_checker
pub fn load_modules(entry: &ModuleUnit, search_paths: &[PathBuf])
    -> Result<BTreeMap<String, ModuleUnit>, Vec<Diagnostic>>;
pub fn check(entry: ModuleUnit, modules: BTreeMap<String, ModuleUnit>)
    -> CheckedProgram;

// pear_runtime: embedded Pear library sources, internal signatures and C runtime location
pub fn signatures() -> BTreeMap<String, FunctionType>;
pub fn effects() -> BTreeMap<String, BTreeMap<String, FunctionType>>;
pub fn source_dir() -> PathBuf;

// pear_verifier
pub fn verify(program: &CheckedProgram, limit: usize) -> Vec<ProofResult>;
pub fn lint(program: &Program) -> Vec<Diagnostic>;
pub struct IncrementalCache { /* worker-owned representation */ }
impl IncrementalCache {
    pub fn new(directory: PathBuf) -> Self;
    pub fn update(&mut self, program: &CheckedProgram)
        -> Result<(Vec<String>, Vec<String>), Vec<Diagnostic>>;
    // Return (reused query keys, repeated query keys).
}

// pear_backend; every entry rechecks result.is_ok()
pub fn discover_toolchain(require_wasm: bool) -> Result<Toolchain, Vec<Diagnostic>>;
pub fn compile(result: &CheckResult, options: &BuildOptions)
    -> Result<BuildArtifact, Vec<Diagnostic>>;
pub fn run(result: &CheckResult, arguments: &[String], options: &BuildOptions)
    -> Result<RunResult, Vec<Diagnostic>>;

// pear_cli library; bin main translates outcome to ExitCode
pub fn check_file(path: &Path, options: &CheckOptions)
    -> Result<CheckResult, Vec<Diagnostic>>;
pub fn run_cli(arguments: &[String]) -> i32;
```

Do not reparse after checking. Preserve the exact AST and NodeIds in the
`CheckedProgram`. Internal compiler faults are not valid user results.
P0xx are syntax diagnostics, P1xx types/refinements, P2xx ownership, P3xx
effects, P4xx state/model, and P5xx tool/backend failures. Existing README P104
is reserved for refinement mismatch and supports its exact edit contract.

## Core data model

`SourceFile` → parser → `ModuleUnit` → module resolver → checker →
`CheckedProgram` → model checker → `CheckResult` → backend or CLI.

`Expr` and `Stmt` each contain `{ id: NodeId, span: Span, kind: ... }`.
Use `Expr::new(kind, span)` and `Stmt::new(kind, span)` for fresh IDs.
`NodeId` is process-unique, not a persistent fingerprint. `.types` and
`.symbols` map these IDs to resolved types and canonical symbol names.
`.functions` and `.refinements` use canonical names. `.dependencies` maps a
query key to its dependency keys. All maps are BTreeMaps for deterministic
serialization. Do not mutate a checked AST.
`CheckedProgram.linear_types` is the checker's authoritative set of concrete
noncopyable types, including generic substitutions, nested fields, and state
payloads. The checker exports `pear_checker::is_linear(program, ty)`.
Backend code uses this metadata, not guesses about class layouts. Legacy
serialized records default this set to empty for loading only; the current
checker repopulates it before any backend use. Empty legacy metadata is not
proof that a type is copyable.
`CheckedProgram.fields` maps each canonical class name to its declared field
names and resolved Types, including explicit/default/constructor fields.
Generic declaration variables remain `Type::Variable` until the backend
substitutes the class's ordered type parameters with concrete nominal
arguments. No unresolved variable may become an allow-any Replay schema.
The checker repopulates this metadata from current declarations even when
reusing bodies. Legacy records may load with an empty field map, but missing
class metadata does not validate a payload or permit decoding arbitrary fields.
`CheckedProgram.state_fields` separately maps canonical state-machine names
to stage names and their resolved payload element Types. It must not be folded
into class field metadata. The checker rebuilds it from current state
declarations even when reusing bodies. Backend state schemas use the canonical
machine object with `__stage: String` and `__payload: Tuple`, enforce the known
stage identity where specified, and validate that stage's exact payload types.
An empty legacy default is not evidence that an arbitrary stage/payload is valid.

`Position.offset` is a zero-based UTF-8 byte offset. Lines and columns count
Unicode code points and are one-based. Span ends are exclusive.
`SourceFile::position` validates character boundaries. CRLF ends at LF.
Tabs count as one logical column. JSON diagnostics use `Diagnostic::to_json`;
raw serde serialization is the internal representation, not the CLI schema.

Names: `module.name`, `module.Class.method`, `module.State.Event`, and
`std.files.Files.read` for an effect operation. Script definitions use
`__main__.name`. Builtins `print`, `log`, `Ok`, `Err`, `Replay`,
`string_replace_first`, and `len` are unqualified. The checker records a
canonical symbol on every resolved name and callable expression.
For `StmtKind::Provide`, `CheckedProgram.symbols[provide_statement.id]` stores
the canonical effect name, such as `std.files.Files`. The backend must read
that binding. A missing binding is an error, not permission to use suffix
matching, the source spelling, or a hardcoded Files fallback.

`FunctionType.returns` is the successful value type. `.fails` lists errors.
Calls to failing functions have `Type::Result`; `.uses` contains canonical
effect names. A successful return in a failing function wraps `Ok` once;
an explicit `Ok` or `Err` return is not double-wrapped. An ordinary class can
be an error payload; no separate error declaration syntax is required.
`FunctionType.call_contracts` carries typed primitive obligations and inferred
generic bounds or shape restrictions on ordinary Pear wrappers.
These obligations survive aliases, class function fields, callable
joins, and generic substitution. Joins preserve the union of obligations;
function coercion must not silently erase them.
Task-lifecycle identities propagate only through validated whole-body parameter
forwarding. A call somewhere inside a function does not make that function a
task entry or join operation. Legacy serialized signatures load an
empty set for compatibility, but old body/type caches must be invalidated or
rechecked before reuse; that default is not evidence of an unconstrained value.
Resolved `Type::Named` nominal and error identifiers are module-qualified:
`std.files.FileError`, `std.data.RefinementError`, or `learning.Problem`.
Unqualified builtin generic constructors (`List`, `Map`, `Set`, `Option`)
are exceptions. Primitive spellings use their dedicated variants.
`Type::named` normalizes primitives only; the checker must resolve every
other short name before storing it in checked type/signature tables.

With one unique `fails` error, the Result error slot is that error Type.
With two or more, it is `Type::Named(ERROR_UNION_NAME, members)`, where each member is
canonical, members are deduplicated, and ordering follows `Type::Ord`
(`BTreeSet` order). With zero fails, no Result wrapper is introduced.
`pear_core::types::ERROR_UNION_NAME` is `"$error-union"`, which cannot be a
source identifier. A user `class Union` remains an ordinary canonical nominal
type such as `orchard.Union`; it cannot collide with the internal sentinel.
Human type formatting displays the internal form as `Union[...]`.
No new Type enum variant is needed. Recording type strings are untrusted data:
they must match a checked canonical schema and cannot introduce or redefine
compiler nominal identities. A short `"FileError"` label alone is invalid.

`ProofResult.status` is only `proved`, `violation`, or `incomplete`.
`.reachable` includes zero for an unreachable stage referenced by a property.
`CheckResult::is_ok` rejects semantic errors, additional errors, and any required
proof that is not proved. Backend entry points must enforce this same gate.
The gate also requires a matching `Proved` result for **every required
module-level ModelDecl** in the entry and imported modules. Missing proof
records fail closed. `ProofResult.name` is `canonical_module.ModelName`,
not a basename or import alias. Use the declared module name where present,
otherwise `__main__` for the entry and the resolver's module-map key for imports.
Programs without required model declarations may have an empty proof list.

## Syntax contract

The complete typed syntax is in `pear-core/src/ast.rs`.
Blocks preserve statements. The final `StmtKind::Expression` is an implicit
result; `StmtKind::Return` is explicit. A match arm with one expression uses
a one-statement Block. Module declarations populate `Program.module`.

| Source feature | Rust representation |
| --- | --- |
| Imports / exports | `StmtKind::Import`, `Import { module, alias, names }`, declaration `.exported` |
| Functions / generic parameters | `FunctionDecl`, `Parameter`, `TypeExpr`, `.type_parameters` |
| Class / construct / destruct | `ClassDecl`, `.constructor` and `.destructor` as FunctionDecl |
| Constructor fields | Parameters implicitly declare fields unless explicitly declared |
| Refinement alias | `StmtKind::Type(TypeDecl)` with `TypeExpr.refinement` |
| Value / type prototype | `StmtKind::ValuePrototype` / `TypePrototype` |
| Deep copy `with` | `ExprKind::With { value, fields }` |
| Ownership call modes | `Parameter.mode`, `Argument.mode`; omitted = `Ownership::Ref` |
| Effects / provider | `EffectDecl` operations are bodyless FunctionDecl; `StmtKind::Provide` |
| Results / try | `ExprKind::Call` to Ok/Err; `ExprKind::Try` |
| Tasks | `StmtKind::Scope`, `ExprKind::Async`, `ExprKind::Spawn`, `ExprKind::Await` |
| Match | `ExprKind::Match`, `MatchArm`, `PatternKind::Variant` |
| Typestate | `StateDecl`, `Transition`, `StatePattern`, `StateTarget` |
| Models | `ModelDecl`, `ModelProperty`; implies uses `ExprKind::Binary` |
| Types / collections | `TypeExpr`, Tuple/List/Map/Set expression variants |
| Bindings / assignment | `StmtKind::Binding`, `Pattern`; Assignment target is Expr |
| Loops / control | If, Repeat, While, For, Break, Continue statement variants |
| Operators / calls | Unary, Binary, CompareChain, Call, Member, Index variants |
| Closures | `ExprKind::Lambda` with a Block body |

Gap choices compatible with README:

- `QuizAttempt()` constructs the start state. `Submit(take attempt, 86)`
  applies an event. `Continue(take attempt)` may return `Err(scored)` without
  changing the refused state or losing ownership.
- `if condition { } else { }`, `while condition { }`, `for item in values { }`,
  `break`, `continue`, and `fn(x: Int) -> Int { x + 1 }` for a lambda.
- `[1, 2]` lists, `{"key": value}` maps in expression position, and `set{1, 2}`
  sets. `{}` in expression position is an empty map. Blocks are grammatical.
- Types use `List[T]`, `Map[K,V]`, `Set[T]`. Generic declarations use
  `fn name[T]` / `class Name[T]`. Calls may infer generic arguments.
- Fields use `var name: Type = value` or `let name: Type = value`.
- `and`, `or`, `not`, `implies`, `==`, `!=`, `<`, `<=`, `>`, `>=`, `in`,
  `+`, `-`, `*`, `/`, `%`, `**`. Boolean operators short circuit. Comparison
  chains evaluate middle operands once.
- Assignment supports `=`, `+=`, `-=`, `*=`, `/=`, `%=`. Evaluate all tuple
  right-hand values before any mutation.
- Int is checked i64, Nat checked u64, Float binary64. Text aliases String.
  Overflow is a failure, not wraparound or C undefined behaviour. Strings are
  UTF-8, indices zero-based, and missing return type is Unit.
- Top-level scripts may use live standard effect providers. Exported functions
  state effects/errors. Private functions infer them.

Further syntax decisions belong in the docs worker's language-gaps record.
Do not silently introduce syntax that conflicts with these shared AST forms.

## Runtime ABI

`runtime/pear_runtime.h` fixes C signatures for values, ownership frames,
classes, results, calls, providers, and task groups.

- Scalar constructors, clones, and calls return one new owner. Implicit
  `pear_clone` rejects recursive destructor-bearing/linear values.
  `pear_is_copyable` reports the runtime value policy. Deliberately shared
  provider/lock descriptors retain their documented shared-resource semantics.
- `pear_drop` releases one owner; NULL is a no-op.
- `pear_assign` clones replacement before releasing the destination payload.
  It preserves the destination address. A frozen destination fails unchanged.
  Scalar `mut` parameter writes use this function, not local pointer replacement.
- `pear_global_set` consumes an owner into context storage. `pear_global`
  borrows the stable stored cell; `pear_global_take` removes its binding and
  returns the owner. Missing-name access fails. Context destruction drops
  remaining globals. Frame owners must detach before global transfer.
- `pear_global_borrow` stores a non-owning alias without cloning its target.
  Teardown and replacement do not drop a borrow slot's target. Taking through
  such a slot fails unchanged. Reject replacing an owning slot by a borrow of
  that same payload; it would remove the only owner. The checker ensures
  borrowed aliases, including field/index aliases, do not outlive their owner
  or overlap owner mutation, replacement, or transfer.
- Tasks observe the same global cells. The checker includes global access in
  capture/conflict analysis and prevents writes/takes overlapping other uses.
  A provider-context copy must not silently clone global language state.
- Borrowed sequence/map/object constructors and setters clone only copyable
  inputs. `pear_sequence_owned`, `pear_map_owned`, `pear_object_owned`,
  `pear_set_field_owned`, `pear_set_index_owned`, and `pear_assign_owned`
  consume supplied owners and preserve payload identity. These functions
  consume inputs on error as well. Detach each input from its previous frame
  before the call. Constructor take parameters must use these transfer paths.
- Field/index/result payload accessors borrow. `pear_field_take` and
  `pear_index_take` move the original element out, leave Unit in the slot,
  and require the checker to mark the container/slot consumed appropriately.
  Borrowed noncopyable values cannot become new owners through cloning.
- `pear_result` consumes its payload. It drops that payload with the result.
- `pear_result_take` detaches the original owned payload. It does not free the
  wrapper: the empty wrapper remains tracked and drop-safe. A second
  extraction fails. Try and consuming match patterns use move-out for
  noncopyable payloads; the checker rejects subsequent stale-binding use.
- `pear_frame_track` takes ownership once; `pear_frame_take` detaches before
  transfer/return. A frame drops remaining owners in reverse order. Frames
  never trace reachability. They are not a collector.
- Freeze is recursive. Explicit `with` deliberately constructs an independent
  object, including a destructor-bearing class when its fields can be copied
  independently. Each intentionally created object has one destructor.
  With must reject true linear/resource fields without an independent-copy
  operation; it must not silently share writable resources.
- Registered parameter modes are NUL-terminated `r`, `m`, `t` strings.
- The caller transfers take arguments; the callee tracks them. Ref/mut stay
  borrowed. A borrowed return may clone only when copyable; owned noncopyable
  returns transfer and detach from the returning frame.
- `pear_register` copies names/modes. `pear_call` resolves a function once
  then calls actual native code. Resolver state must be thread-safe.
- `pear_function` consumes captures into a function value. `pear_invoke` borrows
  the captures and prepends them to explicit arguments of its compiled function.
  The checker uses `Type::Function`; closures do not require an AST interpreter.
- `pear_function_borrowed` snapshots copyable read captures and loans
  noncopyable read captures. It never drops loaned captures. The checker
  preserves each captured owner's lifetime until the closure's last use,
  including task joins, and rejects escaping loans.
- Context failures use `pear_fail`. Expected failures return Err. Generated
  exit paths clean values, restore providers, and join scopes.
- `pear_set_output(context, stdout_path, stderr_path)` selects context-owned
  streams inherited by tasks. NULL restores that standard stream without
  closing stdout/stderr. An open failure preserves both previous streams.
  Close owned streams after joins and global destructors. Serialize a complete
  print/log operation. JIT must not redirect process-global file descriptors.
- `pear_report_error` borrows its payload and writes log-equivalent formatting
  plus one newline to configured stderr. It does not consume the payload.
- Each object destructor runs once, before its fields are released.
- `pear_provide` clones a descriptor; `pear_end_provide` restores the prior one.
- `pear_effect_call_typed` receives an immutable, call-site `const PearType *`
  for the full concrete result type (Result only for a failing operation).
  It decodes Replay data against that schema before returning and validates
  live outcomes without cloning their identity. Missing schemas, unresolved
  type variables, missing providers/recording entries, shape/type mismatches,
  and unsupported opaque Replay values
  fail the context and release invalid owners. They do not synthesize an
  undeclared FileError.
- `PearType` contains kind, canonical name, count, children, field names,
  native refinement callback, and native destructor. Primitive child count
  is zero; List/Set/Refinement use one child; Map/Result use two; Tuple/Object
  use their arity; Union lists its allowed alternatives. Object fields are
  exact declared fields, aligned with child schemas. JSON numeric conversion
  follows the expected Int/Nat/Float type, not a guess from recording data.
- Union decoding must be unambiguous; a raw representation that matches
  multiple distinct members is rejected rather than selecting the first one.
  Expected class destructors attach only after full shape validation, not to
  malformed partially constructed objects.
- Refinement callbacks execute compiled native predicates with one borrowed
  base value and return an owned Bool. Runtime decoding never interprets
  source ASTs. Callbacks run outside replay/recorder locks. Descriptor graphs
  remain immutable and alive through the call; there is no global mutable
  schema registration or eager JIT materialization requirement.
- The old untyped effect entry is allowed only for exact `std.files.Files`
  operations with trusted built-in schemas. Untyped custom effects fail.
- `pear_scope_leave` joins every child, consumes the group, and returns
  Ok(Unit) or the first failure that caused cancellation.
- `pear_scope_fail` consumes a complete body Err result before joining.
  The first failure recorded under the group lock wins and requests
  cancellation. This includes failures from body try/return, not only task
  or context failures. Later failures release their owners once.
  Scope leave's recorded error takes precedence over a pending error from
  awaiting another task. After failure, new spawn calls cannot start work
  and must release any transferred arguments.
- First-failure bookkeeping may retain the same payload identity internally
  with deterministic reference counting. It must use separate Result wrappers,
  not share a mutable wrapper or deep-copy destructor payloads. The final
  release runs the payload's destructor once. This is not tracing/cycle GC.
- `pear_await_take` transfers the original outcome once; its task handle remains
  drop-safe. `pear_await` can repeat-read copyable outcomes, but must move a
  noncopyable outcome at most once. The checker applies the same type policy.
- A task remains group-owned until join even if its handle drops.
- Spawn copies provider context, snapshots copyable ref arguments, loans
  noncopyable ref arguments until join, transfers take arguments, and borrows
  disjoint mut arguments. The checker excludes conflicts through every loan.
- `pear_spawn_invoke` applies the same rule to captured values: copyable
  snapshots and noncopyable loans. Explicit argument modes follow capture
  parameters in the compiled signature. It returns an owned task handle.

- `async` tasks use the private ABI in `runtime/pear_task.h`. A resume function
  returns 0 when the task is pending and 1 when it is complete. The task owns
  its frame storage until the frame is released once. A pause must not move
  borrowed values. See the [async guide](async.md).
- An `Err` from an `async` task is an outcome, not a group failure. The group
  keeps it until `await` observes it or the group exits. Group exit reports the
  unobserved error from the task that finished first. `spawn` and `thread` failures still cancel the group.

Runtime and backend behaviour tests must demonstrate one destructor for
`make() -> Label fails Problem` followed by try/take, one for
`Shelf(take label)`, and one for a task's transferred Label result. C header
compilation and abstract TLA+ models do not prove these ABI properties.

Each generated function uses `PearFunction`. User calls use the checked
canonical name through `pear_call`. Native/wasm register all functions.
ORC compiles one function at its first resolved call; retain engine resources.
Unused functions must remain uncompiled. Static method selection happens
before lowering. Runtime builtins may dispatch by name, but may not evaluate
user ASTs. No target GC, source pointers, or unsafe source construct exists.

Wasm must be real wasm32 output linked by wasm-ld. Console output requires
WASI or a documented host import. Verify with a real host. Unsupported
threads, sockets, or crypto must report capability errors, not fake success.
`async` tasks run on one cooperative WASI worker.

## Standard libraries and Replay

Public APIs and the Files effect come from parsed `stdlib/` Pear declarations.
The loader embeds those files so installed tools do not depend on checkout paths.
`pear_runtime::signatures()` describes typed reserved primitives and core builtins.
Only trusted bundled sources can use `#runtime.bindings.*`. The internal
`pear.runtime.*` names are not source imports. See the
[annotation decision](../decisions/annotations.md).
Codegen maps a primitive through `primitive_target` to its native operation.
Public wrappers retain their compiled definitions for direct and first-class calls.
Explicit effects come from source effect declarations, never a module name.

Modules: `std.files`, `std.maths`, `std.net`, `std.data`, `std.temporal`,
`std.concurrency`, `std.crypto`. `std.files.Files` is exported; read/write
match README. FileError is a separate exported type.

Refinement checks return `Result[RefinedType, std.data.RefinementError]`.
Import that error with `import std.data.{RefinementError}`. A P104 try edit
requires permission for this canonical error. Empty search in String replace
inserts the replacement once at the beginning. Lint warnings alone exit zero.

Minimum API names:

| Library | Operations |
| --- | --- |
| Files | read, write, exists, list, remove, mkdir |
| Maths | abs, min, max, sqrt, pow, sin, cos, floor, ceil, round |
| Net | get, request, tcp_connect, tcp_send, tcp_receive, close |
| Data | sort, range, list, map, set, contains, get, put, keys, values, iterator, next |
| Temporal | now, monotonic, sleep, format, parse |
| Concurrency | thread, join, lock, acquire, release |
| Crypto | sha256, hmac_sha256, random_bytes, constant_time_equal |

Public Pear source owns the signatures for these names.
Use local network fixtures and reviewed crypto, not invented algorithms.
All resource values need deterministic destructors.

Replay path appends `.json` unless already present. UTF-8 recording:

```json
{"version":1,"calls":[
  {"effect":"std.files.Files","operation":"read","arguments":["app.conf"],
   "result":{"Ok":"theme=dark"}}
]}
```

Canonical version-1 Err shape:
`{"Err":{"type":"std.files.FileError","message":"not found"}}`.
Replay requires exact canonical error identities. A short `"FileError"` label
does not match `std.files.FileError`, even for Files. There is no legacy alias,
normalization, or nominal-name suffix fallback. The coordinator explicitly
superseded the earlier prerelease compatibility proposal; old authored fixtures
must be migrated rather than relaxing the typed decoder.
Ignore unrelated top-level metadata. Match effect, operation, and arguments;
consume the next matching unused entry under a lock. A miss fails the runtime
context before user try/match and never falls back to live I/O. Missing
providers, malformed recordings, and type mismatches are infrastructure faults,
not invented declared Err values. A correctly recorded Files Err remains a
typed, catchable `std.files.FileError`.

### Recording actual effects

`pear run source.pr --record recording.json` sets
`BuildOptions.record_path: Option<PathBuf>`. Capture is run-only; compile must
reject a supplied recording path. Backend calls
`pear_record_begin(context, path)` after configuring output and before user
execution. A path without `.json` uses that extension, as Replay does.
The runtime recorder belongs to shared context, not process-global environment.
It records actual canonical effect/operation/arguments and returned Ok/Err
values in the version-1 format. New error payloads retain the actual canonical
class name. Capture is synchronized across child tasks.
Files.read and Files.write results must serialize completely, including errors.
An opaque unsupported result must produce an explicit capability error,
not an invented handle or skipped successful capture.

`pear_record_end(context)` is an idempotent **terminal program finalizer**,
including when no recording was selected. After all program scopes join,
it drains globals/destructors with capture still active, then flushes and
closes the recording. It runs destructors without holding the recorder mutex.
The context remains alive for the backend's final error query/report;
context free sees globals already drained. No user code may run after end.
This ordering includes destructor effects and makes save errors observable.
Begin, serialization, flush, and close failures use `pear_fail`.

Verification must capture a real Files read, change/delete the source file,
and replay the saved value. It must also capture/replay a real FileError.
Recording fixtures alone do not verify capture.

## Models and incremental checks

The verifier may evaluate finite pure model expressions. This is a proof
engine, not a language backend. Unknown conditions, unsupported expressions,
unbounded domains, or exhausted limits yield incomplete, never a false proof.
Explore transition parameters and guards; report vacuity separately.

Cache keys: `type:<canonical>`, `body:<canonical>`, `proof:<canonical>`,
`code:<canonical>:<target>`. Type queries depend on signatures; proofs and code
depend on bodies and transitive bodies. A change from 80 to 79 in passed must
reuse compatible type checks and repeat the model proof. Persist deterministic
fingerprints, not NodeIds. Reuse reports must mean work was actually reused.

## Observable acceptance conditions

| Section | Required observation, not yet established by the foundation |
| --- | --- |
| 01 | Fibonacci 55; simultaneous tuple updates; let assignment rejected |
| 02 | Alias and named imports; private names rejected |
| 03 | Independent nested copies; frozen prototypes; one destructor; first String match |
| 04 | Use-after-take and overlapping borrows rejected; all exits release owners |
| 05 | Explicit effect contracts; try propagation; Replay misses do not perform I/O |
| 06 | Real overlap, inherited providers, cancellation, joining, disjoint writes |
| 07 | 104 rejected for Score; dynamic Ok/Err; exhaustive matches |
| 08 | Invalid known events rejected; guard refusal retains state and owner |
| 09 | 123 reachable states; real violation, vacuity, and incomplete outcomes |
| 10 | Shared text/JSON P104 ranges and edits; try suggestion only with permission |
| 11 | Real ORC/native/wasm output 55; lazy functions; separate startup/execution |
| 12 | Body-dependent proofs, check-only, unused-import lint, two-space format, proof gate |

Additional gates: each library has real tests; Rust and C each meet >=95%
coverage without hiding implementation; executable STE100 docs; benchmark
startup/execution and clean/edit checks; TLA evidence or specific blocker.
Committee review and PR delivery belong to the coordinator.
