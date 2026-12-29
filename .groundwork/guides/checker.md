# Semantic checker

## Entry points

`pear_checker::load_modules` resolves declared module paths below the entry
directory and caller search paths. It parses each dependency once. The loader
preserves module declarations and source spans. Standard imports load embedded
Pear sources from `stdlib/std/`. `stdlib/prelude.pr` supplies ordinary Int, Nat,
Bool, and String prototypes plus the DateTime class and its factories. Direct
`check` clients receive the same standard dependencies and prelude even when
they do not call the filesystem loader.
The loader uses stable `stdlib/...` diagnostic paths and does not consult the
working directory for standard sources. Only exact bundled source units can
use `#runtime.bindings.*`. A declared module name alone grants no permission.
Ordinary imports cannot grant primitive access.
The prelude imports the source DataError, MathError, and Temporal definitions. Its native
conversion helpers retain declared failures. Primitive methods have checked
`self` parameters, including static calls and callable aliases.
Every exported top-level prelude declaration is an implicit fallback name.
Local declarations, lexical values, and explicit imports take precedence.
Private prelude helpers stay private. Resolution records the ordinary canonical
symbol and dependency, so implicit factories follow the same cache and callable
contracts as explicit imports.

`pear_checker::expand_macros` adds functions with fresh IDs before cache
preparation. Direct `check` clients use the same pass. `pear_checker::check`
preserves the original declarations and their node IDs. It builds
canonical declarations, resolves types and imports, computes private effect and
error signatures to a fixed point, and checks bodies and script statements.
The result contains diagnostics, expression types, canonical symbols,
refinement predicates and bounds, and dependency edges.
Each call's callee type contains the instantiated selected signature.
For `fn(T) -> R`, check parameter modes, generic substitution, effects,
failure types and captured owners. Existing inferred function values and
`std.concurrency.Callback[T]` must still work. Check mixed failing and
non-failing branches through direct calls and spawned tasks.
`CheckedProgram.fields` contains resolved canonical class field types.
Declaration signatures and generic class fields remain generic.
`CheckedProgram.state_fields` maps canonical machine names and stages to
resolved payload element types. `Machine.Stage` names a declared concrete stage.

## Ownership and flow

Bindings identify storage, not only source names. A place identifies a storage
root and its field or index projections. Aliases keep the original root.
Distinct fields and known indices are disjoint. An unknown index can overlap
any index. Loans record permission, borrower, and optional task identity.

A block retains loans through the last future use of an alias. Branch joins
combine possible moves, typestates, and active loans. Loop break and continue
edges remain separate. A continuing loop cannot carry a consumed outer owner or
an assumed obsolete typestate into the next iteration. Assignment can reinitialize an
owned place. Read-only parameters cannot write through nested projections.
Frozen prototypes remain frozen through aliases. `with` creates an independent
owner. A task retains its loans until await or group exit. Function global
captures propagate through calls and participate in the same conflict checks.
Capture changes invalidate cached caller checks, even when function types do
not change.

Destructor-bearing classes and resource fields are linear. The checker records
the resolved concrete types in `CheckedProgram.linear_types`.
`pear_checker::is_linear` exposes this decision to code generation.
Linear result extraction, matching, and task outcomes consume their owners.
A ref task capture of a linear value must end before that owner's block ends.
Explicit `with` creates an independent destructor-bearing object, but cannot
copy a nested resource. Constructors and state payloads require `take` for
linear fields. Generic constructor calls check this rule after substitution.

## Type and effect contracts

Int uses checked i64 arithmetic. Nat uses checked u64 arithmetic. An unsuffixed
nonnegative literal is initially inferred as Nat; a fitting constant can be
contextually typed as Int. Dynamic signed-to-unsigned conversion is not implicit.
Numeric refinement predicates can prove constant arguments. Dynamic arguments
need a check. P104 uses the original argument span. It suggests `try` only when
the caller explicitly permits `std.data.RefinementError`.
Fresh list, set, map and tuple literals use a concrete expected member type.
For example, `let xs: List[Int] = [1, 2]` types both literal elements as Int.
Nested and mixed-sign literals follow the same rule. Existing `List[Nat]`
storage does not become `List[Int]`, and a dynamic Nat element does not gain an
implicit signed conversion. Without a concrete expected type, incompatible
collection elements remain an error.

String copyability does not erase borrow lifetimes. A default or `ref` String
parameter is a borrow. `fn echo(s: String) -> String { s }` receives P203.
Use `fn echo(s: String) -> String { s + "" }` for an explicit independent copy.
Alternatively, `fn own(take s: String) -> String { s }` transfers ownership.
The checker does not insert a deep copy to make a borrowed return legal.

Exported functions must state all used effects and propagated errors. Private
functions infer both. Effect names must name declared effects, not modules.
Lexical providers discharge handled effects. Root calls need providers for
custom effects; the builtin Files default remains available. Providers must
implement each canonical operation with compatible parameters, ownership modes,
results and errors. Names ending in `Provider` do not establish conformance.
Only the actual Replay descriptor uses the runtime validation path.

Mutable parameters require invariant place types. A compound assignment must
prove its complete result satisfies the refinement, or explicitly check it.
Runtime primitive bounds reject unsupported numeric and ordered domains and
implicit copies of linear collection elements. Source wrappers infer these
requirements for their own type parameters. Callable types retain the inferred
requirements through aliases and branches. Generic parameters are not wildcard
result types: a body must return the declared generic type, not an arbitrary
concrete or unrelated generic type. `abs` widens refined numeric input to its
base numeric result.

`async` tasks belong to an implicit group at depth zero, or to the nearest
written scope. `task_groups` stores the depth. A loop exit joins only the
written scopes inside the loop. A function exit joins all groups. Fallible
`async` calls stay in `environment.unobserved` until an await. A group exit
propagates the remaining errors at the original call. Check these codes:

| Case | Code |
| --- | --- |
| `async value` without a call | `P205` |
| `spawn` without a written scope | `P205` |
| A task that can outlive a borrowed local | `P203` at the `async` call |
| Access during another task's loan | `P204` at the argument, with a note for the task |
| An unawaited error, or a discarded awaited Result | `P302` |
| A returned task handle, including `async` on the last line | `P206` |

`std.concurrency.thread` is a source wrapper. Its `Callback[T]` alias denotes a
pure, nonfailing zero-argument callable. It requires an active scope and retains
capture loans until join. Only a complete, parameter-for-parameter forwarding
body can transfer the task primitive's caller-scope contract. Other functions
cannot return their local task handles.
`join` consumes a linear outcome once and releases completed task loans.
Stored callable values retain their capture contracts through aliases and
generic class fields. Nested calls release only their own temporary loans.
They do not discard a nested thread's active loans. Wrapped task handles cannot
escape their scope through tuples, objects or results.
Result matches must cover both variants. Track pending assertion results by
binding identity. A branch join keeps the obligation if any path still has it.
`try`, `match` and returned results transfer control of the error. A read or
write alone cannot discharge the obligation.
A guarded state event returns the next
stage on success and the unchanged current stage on refusal.
Module declarations stay at module scope. A local function uses a lambda.
Unsupported local declarations produce a diagnostic instead of being ignored.

## Verification

Run `cargo test -p pear-checker` for semantic tests and the README conformance
sources. Run `cargo fmt -p pear-checker -- --check` for formatting.
The `checker-tests` and `checker-format` Groundwork checks execute these commands.
`checker-coverage` executes `.groundwork/scripts/check-checker-coverage.sh` with
`LLVM_COV` and `LLVM_PROFDATA` set to Rust-version-matched LLVM tools. It measures
every checker implementation file and enforces 95% line and region coverage.
The required workspace coverage harness measures all crates independently.
Passing semantic tests do not establish backend execution or runtime memory
safety. The shared architecture and language decisions remain authoritative:

- [Architecture](architecture.md)
- [Language gaps](../decisions/language-gaps.md)
- [Checked call contracts](../decisions/checker-call-contracts.md)
- [Source standard library](../decisions/source-standard-library.md)
