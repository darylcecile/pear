# Pear language reference

## Status

[The proposal](../README.md) defines the required language.
This reference explains all twelve proposal sections.
It also records the small syntax choices needed to run complete examples.
The Rust compiler implements the proposal example contracts.
The saved local acceptance run passed all 49 migrated manifest cases:
27 valid programs and 22 expected failures.
LLVM ORC, native output, and WebAssembly each printed `55`.
These are local observations, not final project acceptance.
The consolidated verification run and full coverage gate remain pending.
The integrated review accepted six additional boundary corrections.
Opus and Grok closed the bounded correction review with no new findings.
That closure covers N1, N2, and known-stage effects.
It does not claim review of the separate collection-literal follow-up.
The typed runtime boundary has separate passing component tests.
The corrected checker passed 54 tests and its crate coverage gate.
Earlier passing examples do not verify the corrected compiler snapshot.
The new CLI run verifies canonical recordings and fatal Replay misses.
It does not establish final whole-workspace acceptance.
See [the correction record](../.groundwork/decisions/review-corrections.md).
See [proposal coverage](proposal-coverage.md) for assertions and evidence.
See [gap decisions](../.groundwork/decisions/language-gaps.md) for assumptions.
See [Getting started](getting-started.md) to build Pear.
See [Tools](tools.md), [LLVM backends](backends.md), and
[Standard library](standard-library.md) for operational details.

This document uses short sentences, active voice, and consistent terms.
It aims to follow Simplified Technical English.
It does not claim certified ASD-STE100 compliance.

## Example contract

Run example commands from the repository root.
Each example supplies its input values.
The module examples also supply their imported user modules.
Examples that import `std.files` require the standard library.

[The example manifest](../examples/expected.json) separates valid programs from
programs that must fail.
Its `expected` fields are requirements, not observed results.
The manifest keeps its initial `unverified` labels.
It is not the results ledger.
The coverage table links the saved run that checks each case.
Never run an error example as a success test.

## 01. Scripts, functions, and values

A script can contain top-level calls.
`print` and `log` write a value to the console.
Braces define a block.
Indentation does not change the block.
`//` starts a line comment.

`fn` declares a function.
Parameters have names and types.
`->` gives the result type.
`return` ends the function and supplies its result.
Without `return`, the last expression supplies the result.
A function with no result has type `Unit`.

`let` prevents reassignment of a name.
`var` permits reassignment.
Neither declaration makes a class instance a deep immutable prototype.
A name is visible in its block and inner blocks.
A parameter is visible in its function.
A name in an inner block can hide an outer name.
The outer name keeps its value.

`Nat` holds nonnegative 64-bit integers.
`Int` holds signed 64-bit integers.
`Bool` holds `true` or `false`.
`String` holds text.
This reference uses `Text` as an alias for `String`.
These widths are implementation gap decisions.
An overflow reports failure.
It must not silently change the value.

An expected collection type also applies to its fresh literal members.
This includes nested lists, sets, maps, and tuples:

```pear
let values: List[Int] = [1, -2]
let nested: List[List[Int]] = [[1], [-2]]
let unique: Set[Int] = set { 1, -2 }
let names: Map[Int, String] = { 1: "a", -2: "b" }
let pair: (Int, Float) = (1, 2)
```

Fitting numeric literals use the expected member types.
The rule also applies to fresh function arguments and result literals.
It does not convert existing `List[Nat]` storage to `List[Int]`.
A bound `Nat` value does not become `Int` merely by entering a typed list.
Out-of-range literals and incompatible members are rejected.

```pear
fn fib(n: Nat) -> Nat {
  var (a, b) = (0, 1)
  repeat n {
    (a, b) = (b, a + b)
  }
  return a
}

log(fib(10))
```

`repeat n` runs the block `n` times.
For zero, it does not run the block.
A tuple groups values in order.
Tuple assignment evaluates all right-hand values before it changes a target.
Thus, the assignment above uses the old `a` and the old `b`.

Examples: [Fibonacci](../examples/fibonacci.pr),
[zero repeats and tuple assignment](../examples/values.pr), and
[a forbidden reassignment](../examples/error_let_assignment.pr).
The required outputs are `55`, then `2`, `1`, and `0` in the second example.

## 02. Modules and names

`module learning.quiz` names a module.
Each module has a separate namespace.
Declarations are private unless they have `export`.
An import does not make private declarations public.

```pear
module learning.quiz

export type Score = Int{ 0 <= self <= 100 }

export fn passed(s: Score) -> Bool {
  return s >= 80
}
```

An alias imports a module name:

```pear
import learning.quiz as quiz

log(quiz.passed(86))
```

A named import selects public names:

```pear
import learning.quiz.{Score, passed}

let score: Score = 86
log(passed(score))
```

For the complete module examples, resolve `learning.quiz` to
`learning/quiz.pr` below the entry file's directory.
This path rule is an implementation choice.
It is not a package registry or dependency manager.
The standard-library resolver loads the bundled [Pear modules](standard-library.md#read-the-source).
The compiler checks and compiles their source bodies.

Examples: [alias import](../examples/modules/alias.pr),
[named import](../examples/modules/named.pr), and
[private access](../examples/modules/error_private.pr).
Both valid programs must print `true`.
The [namespace example](../examples/modules/namespaces.pr) calls two functions
with the same local name from separate modules.

## 03. Classes and prototypes

A class defines fields and methods.
A constructor initializes an instance.
A destructor runs when its owner releases the instance.
Both methods are optional.
The gap rule makes constructor parameters into fields of the same name.
A field used by a class method resolves to that instance's field.
Method selection occurs at compile time.

```pear
class Label {
  construct(name: Text, grams: Nat) { }
  destruct() { }
  fn bulk() -> Bool { grams >= 500 }
}

prototype small = Label("Anjou", 250)
let large = small with { grams: 750 }

log(large.bulk())
log(small.grams)
```

`prototype small = ...` fixes every field, including nested fields.
`with` creates an independent instance of the same class.
The new instance shares no writable data with the source.
Its changed fields do not change the prototype.
`let large` fixes the name, not all fields of the new object.
A write still needs the correct ownership permission.

A class with a destructor cannot be copied implicitly.
This rule also applies to a value that contains such a class.
A constructor that stores that value needs a `take` parameter:

```pear
class Item {
  construct(name: String) { }
  destruct() { log(name) }
}
class Shelf {
  construct(take item: Item) { }
}

let item = Item("Anjou")
let shelf = Shelf(take item)
```

`Shelf` owns the original item.
The constructor does not create a second item.
`with` is an explicit request for an independent object.
It can create a second destructor-bearing object when its fields can be copied.
Each deliberate object runs its own destructor once.
`with` rejects a resource field that has no independent copy operation.
The [backend ownership tests](../crates/pear-backend/tests/ownership.rs)
exercise constructor transfers and destructor identity.

`prototype String { ... }` has a different purpose.
It declares methods for an existing type.
`self` names the receiver.
The [standard prelude](../stdlib/prelude.pr) uses this pattern to define
`String.replace` and `String.bytes` in Pear.
You can add a different method:

```pear
prototype String {
  fn emphasize() -> String {
    self + "!"
  }
}
```

The supplied `replace` method changes the first literal match in a new string.
It leaves the receiver unchanged.
It does not use a regular expression.
The runtime contract treats an empty search as the first empty match.
It inserts the replacement once at the start.

Examples: [Label copy](../examples/prototypes.pr),
[nested fields](../examples/prototype_nested.pr),
[first string match](../examples/strings.pr), and
[destructor ownership](../examples/destruction.pr).

## 04. Ownership and borrows

Each owned value has one owner.
The owner keeps the value alive.
Pear releases the value when its owner leaves the block or function.
After an ownership transfer, the new owner controls cleanup.

| Form | Permission | Ownership after the call |
| --- | --- | --- |
| `inspect(ref photo)` | Read the value. | The caller keeps it. |
| `crop(mut photo)` | Change the value with exclusive access. | The caller keeps it. |
| `store(take photo)` | Own the value. | The caller loses it. |

The declaration states the same permission as the call.
Omitted `ref` means a read-only borrow.
A borrow does not make a second owner.
`take` does not copy the value.

```pear
class Image {
  construct(width: Nat) { }
}

fn inspect(ref pic: Image) -> Nat { pic.width }
fn crop(mut pic: Image) { pic.width = 10 }
fn store(take pic: Image) { log(pic.width) }

var photo = Image(20)
log(inspect(photo))
crop(mut photo)
log(inspect(ref photo))
store(take photo)
```

Several read-only borrows can be active together.
A mutable borrow excludes all other access to the same value.
A call cannot pass the same value as both `mut` and `ref`.
A borrow ends after its last use.
It cannot outlive its owner.
Using `photo` after the final call above is a compile error.

A mutable argument must keep the destination's type valid.
A refined value cannot be passed as a mutable base-type value that can break
its rule.
The place type must equal the instantiated mutable parameter type.
This rule also applies inside containers.
For compound assignment, the resulting value must satisfy the destination
type.
Checking only the right-hand operand is not sufficient.
The checker proves identity updates or checks every value in a bounded integer
domain of at most 4096 candidates.
Otherwise, `P104` requires an explicit refinement check of the computed result.
It suggests `try` only when the caller permits that refinement error.
The edit replaces the full assignment and groups the right operand.
Checker component tests pass these correction assertions.
Consolidated verification remains separate.

Pear source has no raw pointers or `unsafe` blocks.
Ownership rules do not remove the need to test compiler and runtime memory safety.
The runtime uses ownership frames, not a tracing collector.
It uses internal reference counts for shared task, lock, provider, and error
records.
Those records do not permit arbitrary writable aliases in Pear source.

A value is noncopyable when it owns a destructor-bearing instance or a linear
resource.
The rule applies through nested fields and containers.
Use `take` to move such an existing value into an owning parameter or result.
For example, `Ok(take item)` moves the original item into its result.
An implicit `Ok(item)` cannot copy a noncopyable item.

`String` is copyable, but returning borrowed text does not silently copy it.
`fn echo(s: String) -> String { s }` is rejected with `P203`.
Use an operation that creates independent text, or transfer the owner:

```pear
fn echo(s: String) -> String { s + "" }
fn own(take s: String) -> String { s }

let word = "Anjou"
let copy = echo(word)
let moved = own(take word)
log(copy)
log(moved)
```

Concatenation creates independent owned text.
The caller keeps `word` after `echo`.
The `own` call transfers `word`; the caller cannot use it again.

Examples: [legal calls](../examples/ownership.pr),
[two read borrows](../examples/read_borrows.pr),
[use after transfer](../examples/error_use_after_take.pr), and
[conflicting borrows](../examples/error_borrow_overlap.pr).

## 05. Effects and typed errors

An effect declares operations.
A provider implements those operations.
A module only groups names.
A module is not an effect.

The standard library must export these declarations from `std.files`:

```pear
export effect Files {
  fn read(path: String) -> String fails FileError
  fn write(path: String, content: String) fails FileError
}
```

`FileError` is a separate exported type.
An effect operation has no body in the effect declaration.
`uses` lists effects that a function can call.
`fails` lists errors that it can return.
Private functions infer these lists.
Exported functions must declare complete lists.
Imports make names available.
They do not grant an effect or select a provider.
A provider must implement every operation in the declared effect.
Its parameter modes and types must match exactly.
Its result can be narrower only if it satisfies the declared result type.
Its errors must be a subset of the effect's permitted errors.
A generic operation must work for every declared type argument.
A matching class-name suffix does not establish this contract.
Only the actual builtin Replay provider uses runtime schema validation instead
of static class-operation matching.
Naming a user class `Replay` does not grant this exception.
`uses` does not install a missing capability.
A custom effect needs an available provider when the call occurs.
The checker reports `P301` for a statically missing capability.
The default live Files capability does not make every custom effect available.
A lexical `provide` discharges its handled effect.
Other effects used by the provider remain requirements at that site.
Structural provider and missing-capability checks pass their checker regressions.
Their consolidated verification remains separate.
The [interface example](../examples/effect_interface.pr) declares a user effect.
The [invalid effect example](../examples/modules/error_module_effect.pr)
tries to use a module as an effect.

```pear
import std.files.{Files, FileError}

export fn readConfig(path: String) -> String uses Files fails FileError {
  return try Files.read(path)
}
```

`T fails E` returns `Ok(T)` or `Err(E)` at a call site.
`try` extracts `Ok` or propagates `Err`.
A function can propagate only an error allowed by its `fails` list.
At script level, an unhandled error stops execution with nonzero status.

A result owns its payload.
For a noncopyable payload, `try` and a consuming `match` move that payload.
They do not clone it.
The consumed result binding cannot be used again.
The new owner runs the destructor when it releases the payload.
A copyable result can still supply an independent copied value.

The gap rule uses a class for a user-defined error.
It does not add a separate exception system.
A successful result expression in a failing function supplies `Ok`.
An explicit `Err(value)` supplies the error.
An explicit `Ok(value)` is not wrapped a second time.
Nominal error types use their full module names.
Two error classes with the same short name are not the same type.

```pear
class Problem {
  construct(message: String) { }
}

fn reject() -> Int fails Problem {
  return Err(Problem("rejected"))
}

match reject() {
  Ok(value) => log(value)
  Err(reason) => log(reason.message)
}
```

### Replay

`provide` selects a provider for its block and calls made from that block.
Child tasks inherit that provider.
Leaving the block restores the previous provider on every exit path.

```pear
provide Files = Replay("examples/expected.json") {
  log(try readConfig("app.conf"))
}
```

The fixture manifest contains a version 1 recording.
This is input data, not evidence from a real file read.
Each `calls` entry has an effect, operation, arguments, and one result:

```json
{
  "effect": "std.files.Files",
  "operation": "read",
  "arguments": ["app.conf"],
  "result": {"Ok": "theme=dark"}
}
```

A new error recording uses the canonical type name and complete fields:

```json
{"Err": {"type": "std.files.FileError", "fields": {"message": "not found"}}}
```

The writer keeps the actual error message and all other declared error fields.
Replay also accepts `{"type":"std.files.FileError","message":"not found"}`
as an `Err` payload when the schema has exactly one `String` message field.
This accepts an older data shape, not a short-name alias.
Short names such as `FileError` are not accepted.
The coordinator approved canonical-only version 1 recordings.
This supersedes the earlier short-label compatibility choice.
There is no Files-specific alias or field-validation bypass.
Two error types do not become equal because their short names match.

The compiler supplies the checked result and error types for each effect call.
Replay validates the complete value before user `try` or `match` code runs.
It checks canonical class names, exact fields, nested values, and refinements.
It reconstructs the declared `Int`, `Nat`, or `Float` type.
A union must have exactly one matching alternative.
For example, an untagged positive integer cannot choose between `Int` and `Nat`.
Refinement checks run outside the Replay and recording locks.
Malformed values and unknown type descriptors stop execution.
They do not become fabricated success values or undeclared `Err` payloads.
The native runtime test `typed_boundaries` checks this contract.
Final integrated compiler verification remains separate.

Lists, tuples, and sets use JSON arrays.
Bytes use `{"$bytes":[0,255]}`.
String-key maps use JSON objects.
Other maps use `{"$map":[[key,value]]}`.
A map with only the string key `$map` also uses that pair form.
Functions, tasks, and OS resources cannot be reconstructed from recordings.
A known state uses its canonical machine name, exact stage, and typed payload:

```json
{"Ok":{"type":"__main__.Machine","fields":{"__stage":"Full","__payload":[9]}}}
```

For `Machine.Full` with one `Int` field, the payload must contain one integer.
Another stage cannot satisfy that schema, even with the same payload shape.
The compiler emits an exact-stage check and validates every payload value.
Live valid state results keep their original ownership identity.
An unspecified stage or unresolved generic schema causes a diagnostic.
The backend does not invent a decoder for an unknown type.
See [the standard-library recording contract](standard-library.md#record-and-replay)
for the full format and ownership rules.

Replay consumes the next unused entry with the same effect, operation, and
arguments.
It must coordinate concurrent access to the recording.
The runtime stops execution for a missing entry or absent provider.
It does not return an effect's declared `Err` value for those failures.
An actual recorded and valid `Err` remains catchable.
The accepted correction changes the original missing-entry fixture's outcome,
not its requirement to avoid live I/O.
Replay must not access a real file as a fallback.
The recording format is a gap decision, not original proposal syntax.

Capture real effects with:

```sh
pear run application.pr --record recording.json
```

Capture performs live I/O.
It saves actual arguments and results, including task and global-destructor
effects.
It does not undo file changes.
Recording open, serialization, and save errors stop the run.
An opaque resource cannot become an invented saved handle.
See [record and replay](tools.md#record-and-replay-effects) for commands.
The [capture tests](../crates/pear-cli/tests/recording.rs) compare saved results
after live files change or disappear.
They also check that replayed write operations do not change the filesystem.

Examples: [recorded success](../examples/effects.pr),
[recorded error](../examples/effects_error.pr),
[missing recording entry](../examples/replay_missing.pr), and
[typed error propagation](../examples/typed_errors.pr).

## 06. Concurrent tasks

`scope` creates a task group.
`spawn` starts a task in that group.
`await` waits for a task and obtains its result.
The group must wait for all child tasks on every exit path.
It must also wait for a task that has no explicit `await`.

```pear
scope {
  let a = spawn readConfig("app.conf")
  let b = spawn readConfig("user.conf")
  log(try await a)
  log(try await b)
}
log("Both files loaded")
```

Both tasks use the caller's provider.
The first failure requests cancellation of other tasks in the group.
The group waits for all tasks to stop.
For a domain error, it then reports the original error payload.
The final log runs only after a successful scope exit.
If tasks return domain errors at the same time, the group keeps the first one
that it records.
A failing scope-body `try` also requests cancellation.
A later domain error or canceled sibling does not replace the first domain error.
Runtime faults use a separate failure channel.
An explicit `await` or implicit scope join propagates a child runtime fault
before user `try` or `match` handling.
It does not convert that fault to `ConcurrencyError`.
A real runtime fault remains fatal, even if a domain error started cancellation.
Cleanup clears only cooperative cancellation, not a real runtime fault.
Cancellation is cooperative.
Runtime calls and generated loop checks observe the request.
A blocked host operation can delay task shutdown.

The gap rule requires `spawn` to occur in an active `scope`.
A task handle cannot outlive its group.
Awaiting a task does not create a second task.
For a noncopyable task result, the first `await` transfers the original outcome.
A second `await` of that consumed outcome is a compile error.
Copyable outcomes can be read again as independent values.

A spawned `ref` argument uses an independent snapshot when its value is copyable.
A destructor-bearing or other noncopyable `ref` argument stays borrowed.
The task does not make another owner or run another destructor for that loan.
The owner must live until the child completes and is awaited, or the scope joins.
The checker rejects a loan that outlives that owner.
Mutable task arguments stay exclusive loans.
Task `take` arguments transfer their original owners.
Two tasks cannot write to the same borrowed value at the same time.
The checker must also reject a parent access that conflicts with a live task
borrow.

The standard-library `thread` and `join` functions follow the same group,
loan, and ownership rules as `spawn` and `await`.
`thread` accepts a pure, nonfailing callback with no parameters.
The callback's result determines the task result type.
This includes a function value, not only a direct function name.

```pear
import std.concurrency.{thread, join}

fn seven() -> Int { 7 }
scope {
  let task = try thread(seven)
  log(try join(task))
}
```

Calling `thread` outside a scope is a compile error.
A callback loan remains active until its task joins or its scope exits.
A linear task result can be extracted only once.
Callable aliases must retain these rules.
Stored callbacks retain capture permissions and owner roots.
A function stored in an object field still carries its capture loans.
Source tests and component runs do not replace final integrated verification.

Examples: [inherited Replay](../examples/tasks.pr),
[implicit join](../examples/task_join.pr),
[scope failure](../examples/error_task_failure.pr), and
[conflicting task writes](../examples/error_task_overlap.pr).
Console output alone does not establish parallel execution or cancellation.
The runtime test `concurrency` checks an active-task peak of at least two.
It also checks cancellation and completion before scope return.
The runtime test `task_fault_boundaries` checks fatal child faults, both await
ownership modes, implicit joins, and unchanged domain-error identity.
The [runtime tests](../runtime/tests/runtime_test.c) and
[ownership tests](../crates/pear-backend/tests/ownership.rs) cover these
assertions separately from the manifest.
The retained native runtime component runs passed task, ownership, sanitizer,
and thread checks.
The consolidated report still owns final current-source acceptance.

## 07. Refinement types and results

A refinement adds a condition to a base type.
In `Int{ 0 <= self <= 100 }`, `self` is the value.
Both limits are inclusive.
The compiler rejects a known value that violates the condition.
Thus, `passed(104)` is invalid.

Use `Score.check` for an input that has not been proved valid.
The call returns `Ok(score)` or `Err(reason)`.
The gap contract names the error `std.data.RefinementError`.
Use `import std.data.{RefinementError}` to name that error in a `fails` list.
Do not assume that the error value is a string.

```pear
type Score = Int{ 0 <= self <= 100 }
fn passed(s: Score) -> Bool { s >= 80 }

let raw: Int = 42
match Score.check(raw) {
  Ok(score) => log(passed(score))
  Err(reason) => log(false)
}
```

The result must be `false`.
It means that 42 is a valid score below 80.
An invalid score follows the `Err` arm.
Each `match` must handle both result variants.
An arm introduces its payload name only inside that arm.
An expression match must produce a compatible type in each arm.

Pear can remove a runtime check only after a proof establishes the condition.
An incomplete proof cannot justify its removal.

Examples: [limits and invalid input](../examples/refinements.pr),
[permitted propagation](../examples/refinement_try.pr),
[invalid literal](../examples/error_score_literal.pr), and
[missing result arm](../examples/error_match_incomplete.pr).

## 08. State transitions

A state declaration defines stages and events.
`start` selects the initial stage.
`on` names an event.
`if` gives its guard.
`->` gives its target stage.
Stage data comes from event parameters or earlier stage data.

```pear
state QuizAttempt {
  start Answering
  Answering on Submit(s: Score) -> Scored(s)
  Scored(s) on Continue if passed(s) -> Completed(s)
}
```

The gap syntax `QuizAttempt()` constructs the initial stage.
Use `QuizAttempt.Scored` to name a concrete stage in a type annotation.
Its payload types come from the state declaration.
An unknown stage is a compile error.
Stage annotations do not take extra generic type arguments.
`Submit(take attempt, 86)` consumes an attempt and records its score.
This unguarded event returns the next stage directly.
`Continue(take scored)` consumes a scored attempt.
The guarded event returns a result:

```pear
let attempt = QuizAttempt()
let scored = Submit(take attempt, 86)
match Continue(take scored) {
  Ok(completed) => log("You can continue to the next lesson")
  Err(unchanged) => log("You need at least 80 to continue")
}
```

On success, `Ok` owns the next stage.
On refusal, `Err` owns the unchanged input stage.
The old binding cannot be used in either case.
An event that is invalid for a known stage is a compile error.
`Continue` in `Answering` is not a guard refusal.
It is an invalid transition.

Examples: [a passing score](../examples/quiz_pass.pr),
[a refused score with retained ownership](../examples/quiz_refused.pr), and
[an invalid event](../examples/error_state_event.pr).
The constructor and event call rules are gap decisions.

## 09. Finite models

A model specifies a property of a state machine.
The threshold below is separate from the `passed` function.
This separation lets the checker detect a change in that function.

```pear
model QuizCompletion for QuizAttempt {
  always Completed(s) implies s >= 80
}
```

For the example, the checker explores every score from 0 through 100.
The intended guarded model has 123 reachable states:
one `Answering`, 101 `Scored`, and 21 `Completed`.
The saved local acceptance run observed these counts.
It also observed 102 states and zero `Completed` states for the blocked model.
See [proposal coverage](proposal-coverage.md) for the evidence.

| Result | Meaning |
| --- | --- |
| `proved` | A complete search satisfies the property. |
| `violation` | A reachable state violates the property. |
| `incomplete` | The search cannot establish the property. |

A violation must include a path to the failing state.
Removing the guard permits a score below 80 to complete.
Changing `passed` to accept 79 also violates the model.
There can be more than one valid counterexample.
A test must not require score 42 unless the search order guarantees it.

An invariant is not a progress guarantee.
If the guard rejects every score, the invariant still holds.
The report must show zero reachable `Completed` states.
If a limit stops the search, the result is `incomplete`, not `proved`.
A parameter without a practical finite search domain also needs an explicit
incomplete result.
A 64-bit `Int` is finite, but it has too many values for this model search.
The verifier API accepts a state limit.
The CLI also exposes that limit:

```sh
pear check examples/model_guarded.pr --proof-limit 2 --json
```

The result is `incomplete`.
The saved CLI test also checks this result before each execution mode.
Only `always` safety properties over supported finite expressions are proved.
Unsupported expressions produce `incomplete`, not an assumed value.
See [finite verification](verification.md) for exact domain and expression limits.

Examples: [guarded model](../examples/model_guarded.pr),
[missing guard](../examples/error_model_unguarded.pr),
[changed threshold](../examples/error_model_threshold.pr),
[unreachable completion](../examples/model_unreachable.pr), and
[unrefined integer input](../examples/error_model_unbounded.pr).

## 10. Diagnostics

Text and JSON reports describe the same diagnostic.
The proposal assigns `P104` to the shown refinement mismatch.
Other diagnostic codes come from the compiler contract.
Do not treat an expected semantic category as an observed compiler code.

`pear check --json` uses one-based line and column positions.
The range end is exclusive.
The implementation contract counts Unicode code points, not bytes.
A machine-readable diagnostic includes the source file and range.
When an edit changes error handling, `review` is `true`.

```json
{
  "code": "P104",
  "file": "quiz.pr",
  "range": [16, 8, 16, 11],
  "edit": "try Score.check(raw)",
  "review": true
}
```

This JSON is the proposal's illustrative diagnostic.
It is not output from one of the complete fixtures.
The compiler can suggest `try` only when the caller permits that error.
Otherwise, it must suggest a complete `match`.
Applying an edit does not remove the need to review the error path.

Example: [unchecked input](../examples/error_score_input.pr).
Its manifest requests a `match` edit because the caller has no `fails` list.
The [permitted-error example](../examples/error_score_input_try.pr) declares
`fails RefinementError`.
Its expected edit is `try Score.check(raw)`.

## 11. Run and compile

All execution modes use the same type, ownership, and proof checks.
They pass the same checked program to LLVM.

```sh
pear run examples/fibonacci.pr
pear compile examples/fibonacci.pr
pear compile examples/fibonacci.pr --target wasm
```

`run` requires LLVM ORC just-in-time compilation.
User functions compile on demand.
Launching a native subprocess is not an ORC implementation.
Evaluating the source in an interpreter is not an ORC implementation.

`compile` produces a native executable.
The WebAssembly mode uses `wasm-ld`.
A WebAssembly host must supply console output.
The native executable and the WebAssembly module must execute before their
output is considered verified.
All three modes must print `55`.

Measure startup time and execution time separately.
Do not report a total command duration as both measurements.
The [backend reference](backends.md) documents installation, artifact paths,
and host commands.
The saved local backend test executed all three outputs.
It does not establish all host capabilities for every target.
The current WebAssembly runtime rejects filesystem, network, task, lock,
recording capture, and cryptographic operations with explicit capability errors.
Replay can read saved data from an explicitly preopened WASI directory.
This host permission does not enable live Files operations or fallback on a miss.
It does not replace concurrent tasks with sequential execution.

## 12. Checks after an edit

```sh
pear check
pear lint
pear fmt
```

`check` checks the source without code generation.
`lint` reports unused imports.
`fmt` uses two spaces for each block level.
Formatting must preserve meaning and comments.
Running the formatter twice must not change its second output.

Track dependencies for type checks, proofs, and compiled functions.
A function body can change a proof without changing its type.
If `passed` changes from `s >= 80` to `s >= 79`, compatible caller type checks
can be reused.
The `QuizCompletion` proof must run again.
The new proof must report the violating score 79.
A cache hit must mean that work was actually reused.
A matching source hash alone is not evidence of skipped work.

The implementation reuses checked function results and model results.
The saved edit test reused the caller type check and repeated the proof.
The backend also retains compiled artifacts in `llvm-artifacts` under the
selected cache directory.
ORC reuses each function's LLVM IR.
It still materializes native code on demand in each new engine.
It does not persist JIT machine code between runs.
Native and WebAssembly builds reuse object files and link a new output.

An artifact key includes generated source, target options, runtime/compiler
identity, and transitive code-dependency fingerprints.
A body or dependency change invalidates the affected artifact.
Fresh parser node IDs do not invalidate identical generated inputs.
A cache hit skips that artifact's Clang compilation step.
Tool discovery and linking still need the installed toolchain.
The [cache tests](../crates/pear-backend/tests/support/cache.rs) exercise real
hits and invalidations, not only equality of hashes.

A required `violation` or `incomplete` proof stops `check`, `run`, and
`compile` with nonzero status.
JSON output must distinguish those proof results.
No backend can bypass the proof gate.

Examples: [unused import](../examples/modules/lint_unused.pr) and
[format input](../examples/format_input.pr).
The guarded and changed-threshold model files also form an edit test pair.
Measure clean-check time and one-line-edit time separately.
The saved benchmark contains five samples of each measurement.
It reports process startup, ORC setup, generated execution, clean checks,
unchanged checks, and edited checks separately.
See [the benchmark method](../benchmarks/README.md).

With no file path, `check`, `lint`, and `fmt` select `.pr` files in the current
directory only.
`run` and `compile` select `main.pr`, or the sole `.pr` file if no `main.pr`
exists.
See [Tools](tools.md) for source selection and error exit codes.

## Required standard-library coverage

The original request also requires a standard library.
The table gives the required API groups.
The [standard-library reference](standard-library.md) supplies implemented
signatures, error types, host limits, and examples.

| Category | Required reference and test topics |
| --- | --- |
| Filesystem | Read and write text; file and directory operations; missing paths; permissions; deterministic resource cleanup. |
| Maths | Numeric operations; types; domain errors; precision; overflow. |
| Net | Local client/server tests; connection lifetime; failures; cancellation; host capabilities. |
| Data | Sorting; iterators; maps; sets; lists; element ownership; ordering; empty inputs. |
| Temporal | Clock meaning; duration units; parsing and formatting; waits; invalid input. |
| Concurrency | Threads; joining; locks; ownership; cancellation; race rejection. |
| Crypto | Reviewed algorithm implementations; known test vectors; secure randomness; constant-time comparison contracts. |

Only `std.files`, `Files`, `FileError`, and the String operation above are
specified by the proposal.
The gap contract also supplies `std.data.RefinementError` for runtime validation.
Use the standard-library reference for the other module APIs.
Native and WebAssembly capability support differs.
Builtin generic types are not permission to pass every value type.
Numeric, ordering, and copy rules must follow the operation's actual contract.
Numeric operations accept `Int`, `Nat`, and `Float`.
Ordered operations also accept `String` and `Bytes`.
Refinements can supply these input domains.
`abs` returns the base numeric type because its result can break a refinement.
For example, the absolute value of a negative refined integer is not negative.
Data operations that clone members require those members to be copyable.
This does not prohibit an owning container or an explicit transfer.
The rules remain in force through callable aliases, generic fields, and branch
joins.
The checker rejects unsupported contract erasure.
These are accepted corrections, not unrestricted new generic capabilities.
Builtin function values keep their runtime dispatch through aliases.
ORC uses builtin fallback only for a known runtime operation.
It does not hide a real unknown-function error or replace a compiled user function.
Read the coverage table for their verification status.
The full-project coverage gate remains separate from API documentation and
local conformance results.
