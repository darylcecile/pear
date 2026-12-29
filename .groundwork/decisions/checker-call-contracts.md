# Checked call contracts

Status: accepted correction of the I1, I2, I4, I5 and I6 review findings.

## Reason

A callable signature must describe the values and capabilities that execution
can supply. A provider name, unconstrained type variable, or widened mutable
reference is not evidence for that contract.

## Decisions

- Resolve providers by their canonical class identity. Check every required
  operation. Parameter types and ownership modes are invariant. Results may
  refine the declared result. Errors must be in the declared error set.
  Generic operations must work for every declared type argument.
- Only the actual builtin Replay descriptor bypasses static class-operation
  matching. Runtime Replay decoding must validate the concrete call schema.
- A lexical `provide` discharges its effect. Provider implementation effects
  remain requirements at that site. Private functions infer remaining effects.
  Root calls require a provider for custom effects. `std.files.Files` retains
  its builtin default.
- A mutable argument must have exactly the parameter's instantiated place type.
  Read-only widening does not authorize writes through a refinement.
- A compound write must preserve the whole refinement. Prove identity updates
  or evaluate all possible values of a bounded integer refinement, up to 4096
  candidate values. Otherwise issue P104 and require an explicit check of the
  computed value. Checking only the right operand is not sufficient.
- The runtime catalogue owns builtin bounds. Numeric operations accept numeric
  primitives. Ordered operations accept numeric primitives, String and Bytes.
  Refinements may supply those input domains. `abs` returns the base numeric
  type because it can invalidate a refinement. Cloning data APIs require
  copyable members; owning containers and explicit transfers remain available.
- Function types carry canonical builtin call contracts through aliases,
  generic fields and branch joins. Coercion cannot erase those contracts.
  Capture contracts retain global capture permissions and local closure roots
  through stored callback values. Check global availability at each call,
  not against the script's final moved state.
- Thread callbacks retain the published pure, nonfailing `() -> T` signature.
  Infer `T` structurally. Require an active task scope. Keep capture loans until
  join or scope exit. A linear task outcome can be extracted only once.
  `async` uses the same loans without a written scope. See
  [direct LLVM lowering and async tasks](direct-llvm-async.md).
- Store the instantiated selected callee signature and resolved canonical class
  field schemas in checked output. Keep declaration signatures generic.
- Use `Machine.Stage` for a declared concrete stage type.
  `CheckedProgram.state_fields` records canonical machine names, stage names,
  and resolved payload types separately from class fields. This avoids nominal
  class/stage namespace collisions. Replay validates both the stage label and
  the payload. An unknown stage is not a permissive schema.
- Reuse checked bodies only when the saved checker policy and builtin-bound
  catalogue match the current policy. Rebuild field and linear metadata from
  current declarations even when bodies are reused.

## Consequences and verification

These rules reject programs that previously reached the runtime with unsupported
values or missing capabilities. A refinement update that cannot be proved must
use `.check`, with `try` only when the caller permits RefinementError.
Generic code cannot assume a numeric, ordered, or copyable domain without
evidence. Unsupported function-contract erasure receives a diagnostic.

`crates/pear-checker/tests/checker.rs` covers accepted providers, malformed
operation signatures, root capability scope, refinement writes, higher-order
thread calls, capture lifetimes, builtin bounds and first-class contract flow.
`checker-tests`, `checker-format`, and `checker-coverage` are the local gates.
Backend and runtime execution checks validate actual results and cleanup.

Related: [checker guide](../guides/checker.md),
[language decisions](language-gaps.md).

## Coordinator follow-up: fresh literals and borrowed text

The coordinator accepted a bounded correction after re-review: an expected
collection type must apply the existing scalar literal rules to each fresh
member. Validate fresh List, Set, Map and Tuple members recursively. Defer only
their homogeneous-type inference errors until contextual checking completes;
do not defer ownership, name, or expression errors. A concrete expected type
can discharge those inference errors. An unresolved inferred element type
cannot. Record the resulting container and element types for code generation.
Never reinterpret an existing container's storage or convert a dynamic Nat to
Int through this rule.

Keep the existing String borrow-return rule. String is capable of an independent
copy, but a read-only parameter still borrows its owner's allocation. Return
`s + ""` to request independent text, or declare `take s: String` to transfer
ownership. Do not insert a hidden deep copy for `return s`.

## Hidden global writes

Reason: after a hidden write, a row name could refer to the wrong item. Memory
stayed safe.

- Constructors, including field defaults, publish capture summaries like
  functions.
- Apply destructor captures where an implicit drop can run: scope end, early
  exit (including the `try` error edge), overwrite, list removal, discarded
  state payload, and unfinished call or collection.
- Only a definite move cancels a release. A move in one branch does not.
- An effect operation call uses the captures of the lexical `provide` provider,
  including forwarding between operations.
- With no known provider, keep the effect in `uses`. Do not record possible
  provider captures for the call. Still check local conflicts, including tasks,
  against all possible providers.
- A destructor that uses an effect with no known provider takes the captures of
  all possible providers. Implicit drops do not propagate `uses`.
- These rules are compile-time only, with no runtime or codegen change. The
  checker cache policy is `source-stdlib-call-contracts-v5`.
