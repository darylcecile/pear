# Pear language reference

Pear checks types, ownership and effects before it runs your program.
Start with a script. Add functions for repeated calculations.
Add a stronger rule when you need to prevent a specific error.

| Task | Read |
| --- | --- |
| Write a script or calculate a value | [01. Functions](#01-scripts-functions-and-values), [operators and control flow](expressions.md) |
| Store or transform data | [Collections](expressions.md#choose-a-collection), [lambdas](expressions.md#pass-a-function), [generics](expressions.md#reuse-code-for-different-types) |
| Search text or check its format | [String methods](standard-library.md#value-methods), [regular expressions](regex.md) |
| Share code or group data with methods | [02. Modules](#02-modules-and-names), [03. Structs, classes and prototypes](#03-structs-classes-and-prototypes) |
| Describe a declaration or generate related functions | [Annotations and macros](macros.md) |
| Control who can change or release a value | [04. Ownership](#04-ownership-and-borrows) |
| Handle failure or replace live I/O | [05. Effects and errors](#05-effects-and-typed-errors), [Replay](#replay) |
| Run independent operations together | [06. Tasks](#06-concurrent-tasks), [first async program](async.md) |
| Limit a value or the order of operations | [07. Refinements](#07-refinement-types-and-results), [08. State transitions](#08-state-transitions) |
| Show a window with buttons, text and lists | [Views](#views), [Build a user interface](ui.md) |
| Check a rule for every reachable state | [09. Finite models](#09-finite-models) |
| Fix, run and check a program | [10. Diagnostics](#10-diagnostics), [11. Targets](#11-run-and-compile), [12. After an edit](#12-checks-after-an-edit) |

## Status

The section numbers follow the [language proposal](../README.md).
This guide uses the compiler's [syntax decisions](../.groundwork/decisions/language-gaps.md)
and [checked contracts](../.groundwork/decisions/review-corrections.md).
See [proposal coverage](proposal-coverage.md) for evidence and limits.

## Example contract

[Install or build Pear](getting-started.md). Save each example separately as
`main.pr` unless the instructions name another file. Run `pear run main.pr`.
Run commands that use `examples/` from the repository root.

The [example manifest](../examples/expected.json) gives expected results, not
test reports. Some examples must fail. Check the stated error or proof result
for those files. See [testing](testing.md) and the [agent guide](agents.md).

## 01. Scripts, functions, and values

A script can contain just `print("Hello")`. No `main` function is necessary.
Use top-level calls to start work. Use `print` or `log` for console output.

```pear
fn fib(n: Nat) -> Nat {
  var (a, b) = (0, 1)
  repeat n {
    (a, b) = (b, a + b)
  }
  return a
}

log(fib(10))  // 55
```

- `fn` declares a function. `n: Nat` accepts a nonnegative integer.
  `-> Nat` specifies the result type. Omit `->` for a `Unit` result.
- Use `return` to end a function. Otherwise, the final expression gives
  the result. Use `return` without a value for an early `Unit` return.
- Use `let` to prevent reassignment. Use `var` for values that change.
  A block can hide an outer name without changing the outer binding.
- `(a, b)` binds both parts of a tuple. The assignment reads both old
  values before it changes either target.
- `repeat n` runs the block `n` times. `fib(0)` skips the block and returns 0.

Use braces for blocks. Indentation does not define a block.
Separate statements with a newline or `;`. You can break a line after an
operator. Use `//` for one line and `/* ... */` for a block comment.
Block comments can nest. Start names with a letter or `_`. You can also
use digits after the first character. Do not use keywords as names.

### Choose a programming style

You can combine these styles in one script.

- **Imperative:** use a loop for a sequence of updates, as in `fib`.
- **Functional:** calculate a result from the inputs without changing them.
  Pass a function as a value to let the caller choose a calculation.
- **Object-oriented:** use a class when several operations need the same fields.
- **Declarative:** use a state machine to specify permitted operations at
  each stage. Use a model to specify a rule that must always hold.

See [types](expressions.md#choose-a-type), [operators](expressions.md#combine-values),
[branches](expressions.md#choose-a-branch), [loops](expressions.md#repeat-work)
and [default and named arguments](expressions.md#call-a-function).
Compare [Fibonacci](../examples/fibonacci.pr),
[tuple assignment](../examples/values.pr) and [name scope](../examples/scopes.pr).
Pear rejects [reassignment to `let`](../examples/error_let_assignment.pr).

## 02. Modules and names

Use a module to give related declarations a namespace.
Keep names private unless another module needs them.
Save this module as `learning/quiz.pr` below the directory that contains `main.pr`:

```pear
module learning.quiz

export type Score = Int{ 0 <= self <= 100 }

export fn passed(s: Score) -> Bool {
  s >= 80
}
```

`export` makes `Score` and `passed` public. The [refinement](#07-refinement-types-and-results)
limits scores to 0 through 100.

Use a module alias to show where a name comes from.
This also prevents a conflict with another `passed` function.
Save this entry file as `main.pr`:

```pear
import learning.quiz as quiz

log(quiz.passed(86))  // true
```

Alternatively, import just the names that you need:

```pear
import learning.quiz.{Score, passed}

let score: Score = 86
log(passed(score))  // true
```

Pear maps the dots in a module name to directories.
Use `pear check main.pr -I lib` to add a search directory. Use the same
option for `run` or `compile`. This option does not download packages.

Pear bundles and compiles the [standard modules](standard-library.md#read-the-source).
Standard imports work outside a checkout. A local file cannot replace
a bundled module. Only bundled sources can use private runtime bindings.
Do not copy `#runtime.bindings` directives into application code.
Local names and explicit imports take precedence over implicit prelude names.

Compare [aliases](../examples/modules/alias.pr), [named imports](../examples/modules/named.pr)
and [separate namespaces](../examples/modules/namespaces.pr).
An import cannot expose [private names](../examples/modules/error_private.pr).

## 03. Structs, classes and prototypes

- Use a tuple for a few values that you identify by position, such as `(6, 4)`.
- Use a struct for a copyable value with a distinct type and named fields.
- Use a class if you need to change fields, run a custom constructor or release a resource.

### Copy a struct

A classroom has four rows of six seats. Add one row to a copy of the seating plan.

```pear
struct Size(columns: Nat, rows: Nat)

prototype Size {
  fn seats() -> Nat { self.columns * self.rows }
}

let room = Size(6, 4)
let larger = room with { rows: 5 }
log(room.seats())                         // 24
log(larger.seats())                       // 30
log(larger == Size(rows: 5, columns: 6))  // true
```

Specify a type for each field. Do not add a body to the struct declaration.
Supply the arguments in field order or name each argument.
`let copy = room` copies the value. You can still use `room`.
`with` makes a copy with new values for the specified fields.
`==` compares the fields of two values of the same struct type.
Two different struct declarations define different types, even if their fields match.

Use `prototype Size` to add read-only methods. `self` refers to the current value.
With `var`, you can replace the whole value. You cannot change a field
or pass it with `mut` or `take`. This includes nested fields.

Use immutable, copyable field types such as `Nat`, `Bool`, `String` or another struct.
A struct cannot contain itself, a class instance or an owned resource.
It cannot have a `destruct()` method.

Run the [seating example](../examples/structs.pr).
See [how Pear stores these values](backends.md#structs-and-plain-classes).

### Create a class instance

`construct` initializes an instance. Its parameters also declare fields.
Inside a method, a field name refers to the current instance.
Pear selects the method at compile time.

```pear
class Label {
  construct(name: Text, grams: Nat) {}
  fn bulk() -> Bool { grams >= 500 }
}

prototype small = Label("Anjou", 250)
let large = small with { grams: 750 }

log(large.bulk())  // true
log(small.grams)   // 250
```

Use `prototype small = ...` for a fixed starting value.
Pear freezes all its fields, including nested fields.
`with` makes another instance of the same class. It shares no writable
data with the source. `let large` fixes the name. It does not freeze
the whole object. Writes still need [permission](#04-ownership-and-borrows).

If all fields have defaults, you can omit `construct`.
Use a `var` field for state that a method must change.

```pear
class Counter {
  var count: Nat = 0
  fn increment() { count += 1 }
}
var counter = Counter()
counter.increment()
log(counter.count)  // 1
```

### Release an owned value

Use an optional `destruct()` method for cleanup. Pear calls it when the
owner releases the instance. A class with a destructor cannot be copied
implicitly. The same rule applies to a value that contains that class.

```pear
class Item {
  construct(name: String) {}
  destruct() { log(name) }
}
class Shelf {
  construct(take item: Item) {}
}

let item = Item("Anjou")
let shelf = Shelf(take item)
```

`Shelf` takes the original item. When Pear releases the shelf, the item
prints `Anjou` once. Use a `take` parameter to store a noncopyable value.
An explicit `with` can make a second instance with its own destructor.
Each instance runs its destructor once. Pear rejects `with` if it cannot
copy a resource field independently.

### Add a method to a type

Use `prototype String { ... }` to add methods, not to freeze a value.
`self` names the receiver.

```pear
prototype String {
  fn emphasize() -> String { self + "!" }
}

let name = "green pear"
log(name.replace("green", "ripe").emphasize())  // ripe pear!
log(name)                                       // green pear
```

The [prelude](../stdlib/prelude.pr) defines `String.replace` and `String.bytes`
in Pear. `replace` changes only the first literal match in a new string.
It does not use a regular expression. An empty search inserts the replacement
once at the start.

See [labels](../examples/prototypes.pr), [nested fields](../examples/prototype_nested.pr),
[strings](../examples/strings.pr), [cleanup](../examples/destruction.pr)
and the [ownership tests](../crates/pear-backend/tests/ownership.rs).

## 04. Ownership and borrows

An owner keeps a value alive. Pear releases the value when its owner leaves
the block or function. After a transfer, the new owner controls cleanup.
Choose the least permission a function needs. Use the same mode in the
declaration and the call.

| Call | Permission | Can the caller use `photo` after the call? |
| --- | --- | --- |
| `inspect(photo)` or `inspect(ref photo)` | Read only. | Yes. |
| `crop(mut photo)` | Change the original with exclusive access. | Yes, with the changes. |
| `store(take photo)` | Take ownership without a copy. | No. |

```pear
class Image {
  construct(width: Nat) {}
}

fn inspect(ref pic: Image) -> Nat { pic.width }
fn crop(mut pic: Image) { pic.width = 10 }
fn store(take pic: Image) { log(pic.width) }

var photo = Image(20)
log(inspect(photo))      // 20
crop(mut photo)
log(inspect(ref photo))  // 10
store(take photo)        // 10
```

`ref` is the default in declarations and calls. A borrow creates no new owner.
Several readers can borrow the same value at once.
A `mut` borrow excludes every other access to that value.
Do not pass the same value as both `mut` and `ref` in one call.
Pear tracks access through aliases, fields and indices.
If an index is unknown, it can overlap another index.

A borrow ends after its last use. It cannot outlive its owner.
A [task](#06-concurrent-tasks) can keep a borrow active beyond the call.
Do not read a value after `take`, even if only one branch moved it.

### Return an owner, not a borrow

`String` permits independent copies. But `fn echo(s: String) -> String { s }`
would return a borrow. Pear reports `P203`. Choose one of these operations:

```pear
fn echo(s: String) -> String { s + "" }
fn own(take s: String) -> String { s }

let word = "Anjou"
let copy = echo(word)
let moved = own(take word)
log(copy)
log(moved)
```

Concatenation creates independent text. The caller keeps `word` after
`echo` but loses it after `own`. Some values, such as open sockets,
do not permit independent copies. This restriction applies through nested
fields and containers. Use `Ok(take item)` to move such an item into a result.

Pear source has no raw pointers or `unsafe` blocks.
The runtime uses ownership frames, not a tracing garbage collector.
It uses internal reference counts for shared task, lock, provider and error
records. These counts do not grant shared write access.
Memory safety still depends on the compiler, runtime and host.

Compare [legal calls](../examples/ownership.pr) and [two readers](../examples/read_borrows.pr)
with [use after transfer](../examples/error_use_after_take.pr)
and [conflicting borrows](../examples/error_borrow_overlap.pr).

## 05. Effects and typed errors

Use an **effect** to specify operations without choosing their implementation.
Use a **provider** to implement them. Use a **typed error** when the caller
can respond to a failure. A function can need an effect, return an error,
do both or do neither.

| Keyword | Purpose |
| --- | --- |
| `import` | Bring public names into scope. This does not grant an effect. |
| `effect` | Declare operations and their signatures without bodies. |
| `uses` | List the effects that a function needs, not module names. |
| `provide` | Select an implementation for a block and its calls. |
| `fails` | List the errors that can reach the caller. |

### Supply an operation

Use a custom effect when the caller must choose how to get a value.
Here the caller supplies a fixed price. The calculation does not need to
know where the price came from.

```pear
effect Price {
  fn cents(fruit: String) -> Nat
}
class Fixed {
  construct(amount: Nat) {}
  fn cents(fruit: String) -> Nat { amount }
}
export fn bill(count: Nat) -> Nat uses Price {
  count * Price.cents("pear")
}

provide Price = Fixed(25) {
  log(bill(4))  // 100
}
```

Pear infers effect and error lists for private functions.
If a private function declares a list, that list must be complete.
Declare all required effects and propagated errors on exported functions, even
when a private function called by the exported function causes them.
Separate multiple names with commas.
`uses Price` does not install a provider. A missing custom provider can
cause `P301`. Native Pear supplies a default provider for `std.files.Files`,
not for every effect.

`provide` handles the named effect only. Supply any other effects that
the provider needs. Child tasks inherit the provider.
Pear restores the previous provider on every exit from the block.

Pear checks which global values a provider can read, change or take.
If the caller supplies the provider, Pear checks for conflicts with each
possible provider inside the function. For example, two tasks cannot use
the same effect at the same time if a provider can change the same global
value. Put `provide` around the calls inside the function to select a
specific provider.

If a destructor uses an effect, Pear checks all possible providers and
can also report a conflict in the caller. To select a provider, put
`provide` in the function that owns the object.

The provider must implement every operation. Parameter types and ownership
modes must match exactly. A narrower result must satisfy the declared type.
The provider can return only declared errors. A generic operation must work
for every permitted type argument. A class name alone proves none of this.

See [an effect declaration](../examples/effect_interface.pr) and
[a module used incorrectly as an effect](../examples/modules/error_module_effect.pr).

### Handle or pass on an error

A call to `fn ... -> T fails E` gives a `Result[T, E]`.
Use `match` to handle both outcomes here. Use `try` to extract success or
return the error to the caller. At script level, `try` stops the program
with a nonzero status on failure.

```pear
class Problem {
  construct(message: String) {}
}

fn divide(total: Nat, count: Nat) -> Nat fails Problem {
  if count == 0 { return Err(Problem("empty box")) }
  total / count
}

match divide(12, 0) {
  Ok(value) => log(value)
  Err(reason) => log(reason.message)
}
log(try divide(12, 3))
```

This prints `empty box` and then `4`. The explicit check prevents division
by zero. A runtime arithmetic fault is not a `Problem` result.

Use an ordinary class for a domain error. Pear wraps a successful value
in `Ok` once. It does not wrap an explicit `Ok` or `Err` again.
Error types include their module names. Two errors with the same short name
can have different types.

A result owns its payload. For a noncopyable payload, `try` and a consuming
`match` move the payload. Do not reuse the consumed result.
A copyable result can supply an independent copy.
See [typed error propagation](../examples/typed_errors.pr).

### Replay

Use the built-in `Replay` provider to run real program logic with saved
effect results. This example reads the recording, not a live `app.conf`.
Run it from the repository root.

```pear
import std.files.{Files, FileError}

export fn readConfig(path: String) -> String uses Files fails FileError {
  try Files.read(path)
}

provide Files = Replay("examples/expected.json") {
  log(try readConfig("app.conf"))  // theme=dark
}
```

The [Files module](../stdlib/std/files.pr) exports `Files` and `FileError`.
The `read` operation returns text or a `FileError`.
`try` in `readConfig` can pass that error on because `fails FileError` permits it.

Replay consumes the next unused entry with the same effect, operation and
arguments. Each identical call needs a separate entry.
Concurrent calls share the recording. Do not assume which task gets the
first identical entry. A version 1 recording can contain this call:

```json
{"version":1,"calls":[
  {"effect":"std.files.Files","operation":"read",
   "arguments":["app.conf"],"result":{"Ok":"theme=dark"}}
]}
```

For a recorded failure, replace the `result` value with a typed error:

```json
{"Err":{"type":"std.files.FileError","fields":{"message":"not found"}}}
```

- A valid recorded `Err` reaches `try` or `match`.
- A missing entry, an absent provider or invalid data stops execution
  before error handling. Replay never uses live I/O to fill a gap.
- Only the built-in Replay uses runtime decoding instead of static method
  checks. Naming a user class `Replay` gives it no special access.

Use the full class name and every declared field. Replay also accepts an
older `message` field beside `type` for errors with just one `String` message.
It does not accept the short name `FileError`.
It checks nested values and refinements and restores numeric types.
A union must match exactly one alternative. For example, a positive integer
alone cannot select between `Int` and `Nat`.

For a state result, use the exact machine, stage and payload:

```json
{"Ok":{"type":"__main__.Machine","fields":{"__stage":"Full","__payload":[9]}}}
```

Here `Machine.Full` holds one integer. A different stage cannot substitute
for it. An unspecified stage or unresolved generic schema causes a diagnostic.
Live results keep their ownership identity. Functions, tasks and operating
system resources cannot be reconstructed.
See [recording formats](standard-library.md#record-and-replay) for collections,
bytes, maps and other values.

To capture real effects, run `pear run application.pr --record recording.json`.
**Capture performs live I/O.** It does not undo writes.
It saves arguments and results, including calls from tasks and global
destructors. Review the data before sharing it. Open, serialization and
save errors stop the run.

See [capture commands](tools.md#record-and-replay-effects),
[capture tests](../crates/pear-cli/tests/recording.rs),
[saved success](../examples/effects.pr), [saved failure](../examples/effects_error.pr)
and [a missing entry](../examples/replay_missing.pr).

## 06. Concurrent tasks

Put `async` before a call to start it without waiting for it.
Use a normal call if the next step needs the result immediately.
For a first program and exercises, see [Do two things at the same time](async.md).

Run this example from the repository root on a native host:

```pear
import std.files.{read}

let title = async read("examples/async/title.txt")
let author = async read("examples/async/author.txt")

match await title {
  Ok(text) => log(text)
  Err(error) => log("Untitled")
}
match await author {
  Ok(text) => log(text)
  Err(error) => log("Unknown author")
}
```

`async read(path)` returns a `Task`. `await` waits for the task and returns
the result of the call. `read` can fail, so its task holds a `Result`.
You do not need `try` to start it. Use `try await title` to pass an error on,
or `match await title` to handle it. The output order does not tell you which
task finished first.

### Choose what to start

`async` accepts a call to a function, module function, method, constructor,
effect operation or function value. The function needs no special declaration.

```pear
fn seven() -> Int { 7 }

let label = "  Moon  "
let callback = seven
let name = async label.trim()
let answer = async callback()
log(await name)    // Moon
log(await answer)  // 7
```

`async` starts only the outer call. Your code evaluates the receiver and the
arguments first, once and in order. If one of them fails, the task does not start.

`async callback` is not a call. Pear reports `P205`. Write `async callback()`.
Pear reports `P002` for `async fn`. Put `async` at the call instead.
A `view` cannot start or await a task while it builds. Pear reports `P610`.
Put the task in an action, such as `on_click`.

### Know which group waits

Each function, method, callback and script has a group for the calls it starts.
Pear waits for the group on every exit, including an early `return`.
It also waits for a task whose handle you do not keep. A task handle cannot
leave its group. Pear reports `P206` if you return one. This includes an `async`
call on the last line of a function. Put that call in a `scope`.

Use `scope` to finish some tasks before the next line:

```pear
fn greet(name: String) {
  log("Hello, " + name)
}

scope {
  async greet("Mia")
}
log("Everyone is here")
```

The nearest `scope` in the same function owns the task.
A `scope` in the caller does not own tasks that the called function starts.

### Choose how to pass data

| Task argument | Rule until `await` or the end of the group |
| --- | --- |
| `ref` to a copyable value | The task reads an independent snapshot. |
| `ref` to a noncopyable value | Keep the original owner alive. Do not change or move the value. |
| `mut` | Only the task can access that value. |
| `take` | The task owns the original. The caller loses it at the call. |

These rules also apply to captured data and stored callbacks.
A top-level value that the called function uses directly is not a snapshot.
The task uses the original, so do not change it until the task ends.
If the value is copyable, pass it as an argument to give the task a snapshot.

Awaiting a task does not start it again. You can read a copyable outcome
again. The first `await` moves a noncopyable outcome. A second one is an error.

Two tasks cannot change one value at the same time. This program reports `P204`
at the second `photo`. A note gives the location of the first task:

```pear
class Photo {
  construct(width: Nat) { }
}

fn crop(mut photo: Photo, width: Nat) {
  photo.width = width
}

var photo = Photo(100)
let a = async crop(mut photo, 80)
let b = async crop(mut photo, 60)
await a
await b
```

Put `await a` before the second call. Pear reports `P203` if a block that owns
a borrowed value can end before the task. Await the task in that block, or put
the call in a shorter `scope`.

### Handle an async error

An `Err` result stays in its task. It does not cancel other tasks, and you can
start more calls after it. `await` only reads the result.

If an error leaves the function, script or `scope`, Pear requests cancellation
of the unfinished tasks in that group. It waits for their cleanup and keeps
the original error.

On a normal exit or an early `return`, Pear waits for every task. It then
reports an error from a task that you did not await. If more than one failed,
Pear reports the first one to finish. The start order does not decide this.

These rules apply to errors in `fails`. A function without `fails` can return a
`Result` as normal data. Pear does not report an `Err` in that data for you.

An exported function must list each error that can leave it in `fails`. This
includes an error from a task that you did not await. If a private function has
no `fails` list, Pear infers the errors. If it has a list, the list must be
complete. Pear reports `P302` for a missing error: at `try await`, or at the
`async` call if you do not await the task.
If every path handles the result, you do not need `fails`.

The same rules apply to `uses`. Pear reports `P301` for a missing effect.
An `await` that discards a `Result` is also `P302`.

### Stop the group at the first failure

`spawn` also starts a call, but it always needs a written `scope`.
Without one, Pear reports `P205`. Use it when one failure makes the other
work useless.

```pear
import std.files.{Files, read}

provide Files = Replay("examples/expected.json") {
  scope {
    let app = spawn read("app.conf")
    let user = spawn read("user.conf")
    log(try await app)
    log(try await user)
  }
}
log("Both files loaded")
```

| | `async` | `spawn` |
| --- | --- | --- |
| Group | The function or script, or the nearest `scope` | The nearest `scope`, which you must write |
| A task returns `Err` | Other tasks continue | Pear requests cancellation of the group |
| Use it for | Results that you handle separately | Work that must all succeed |

The first `spawn` or `thread` failure cancels the group, even if the group also
has `async` calls. Pear waits for all children and keeps the first error it
recorded. A later error or a canceled task does not replace it.

Use `thread` for a pure, nonfailing callback with no arguments that needs its
own operating system thread. `thread` and `join` can themselves fail.

```pear
import std.concurrency.{thread, join}

fn seven() -> Int { 7 }
scope {
  let task = try thread(seven)
  log(try join(task))  // 7
}
```

### Know the limits

Cancellation is cooperative. Runtime calls and loop checks observe the request.
A blocked host operation can delay shutdown.

A runtime fault, such as an integer overflow, is always fatal. You cannot
handle it with `try` or `match`. Pear does not turn it into `ConcurrencyError`.

See the [async examples](../examples/async/), [inherited Replay](../examples/tasks.pr),
[implicit join](../examples/task_join.pr), [group failure](../examples/error_task_failure.pr)
and [conflicting writes](../examples/error_task_overlap.pr).
See [services](services.md) for network I/O.

## 07. Refinement types and results

Use a refinement when only some values of a type are valid.
In `Int{ 0 <= self <= 100 }`, `self` means the candidate value.
Both limits are inclusive. Pear rejects a known invalid argument such as
`passed(104)`. Check external input before you pass it to `passed`.

```pear
type Score = Int{ 0 <= self <= 100 }
fn passed(s: Score) -> Bool { s >= 80 }

let raw: Int = 42
match Score.check(raw) {
  Ok(score) => log(passed(score))
  Err(reason) => log("invalid score")
}
```

This prints `false`: 42 is valid but below 80.
Change `raw` to `104` to see `invalid score`.
`Score.check` returns `Result[Score, std.data.RefinementError]`.
Pear can remove a runtime check only if it proves the condition.

### Preserve a rule during an update

Check the new value, not just the amount you add.
Import `RefinementError` to name it in a `fails` list.

```pear
import std.data.{RefinementError}

type Score = Int{ 0 <= self <= 100 }
fn bonus(mut score: Score, delta: Int) fails RefinementError {
  score = try Score.check(score + delta)
}

var current: Score = 95
match bonus(mut current, 6) {
  Ok(_) => log("added")
  Err(error) => log("out of range")
}
log(current)  // 95
```

`Score.check(101)` fails before the assignment. `current` keeps its old value.
A `mut` argument must have exactly the parameter type after substitution.
Do not pass `Score` as `mut Int` or `List[Score]` as `mut List[Int]`.
The function could write an invalid score.

For a compound update, Pear can prove that the value stays the same.
It can also check all candidates in a bounded integer range of at most 4096 values.
Otherwise, `P104` requests a check of the whole computed value.
For `s += x + y`, preserve the grouping in `Score.check(s + (x + y))`.

See [limits](../examples/refinements.pr), [propagation](../examples/refinement_try.pr),
[an invalid literal](../examples/error_score_literal.pr) and
[a missing result arm](../examples/error_match_incomplete.pr).

## 08. State transitions

Use a state machine when an operation is valid only at a specific stage.
For example, a learner must submit a score before asking to continue.
Save this script as `main.pr` for the next section.

```pear
type Score = Int{ 0 <= self <= 100 }
fn passed(s: Score) -> Bool { s >= 80 }

state QuizAttempt {
  start Answering
  Answering on Submit(s: Score) -> Scored(s)
  Scored(s) on Continue if passed(s) -> Completed(s)
}

let attempt = QuizAttempt()
let scored: QuizAttempt.Scored = Submit(take attempt, 86)
match Continue(take scored) {
  Ok(completed) => log("You can continue")
  Err(unchanged) => log("You need at least 80")
}
```

Read a rule from left to right: current stage, event, optional condition,
next stage. The stage can carry data from the event or the previous stage.

1. `QuizAttempt()` creates the `start` stage, `Answering`.
2. `Submit` consumes the attempt and stores the score. It has no guard,
   so it returns `QuizAttempt.Scored` directly.
3. `Continue` consumes the scored attempt. Its `if` condition is a guard.
   `Ok` owns the next stage. `Err` owns the unchanged scored attempt.

Change `86` to `42` to test refusal. To retry after refusal, use
`Continue(take unchanged)` inside the `Err` arm. Do not reuse `scored`.
A call to `Continue` in `Answering` is a compile error, not a refusal.

Use `Machine.Stage` to require a concrete stage in a signature.
Pear gets its payload types from the declaration. Do not add type arguments
to the stage name. An unknown stage is an error.

See [success](../examples/quiz_pass.pr), [refusal and retry](../examples/quiz_refused.pr)
and [an invalid event](../examples/error_state_event.pr).

## 09. Finite models

Use a model to check a safety rule for all reachable states, not just
the score in a test. Append this declaration to the previous script:

```pear
model QuizCompletion for QuizAttempt {
  always Completed(s) implies s >= 80
}
```

Specify `80` independently of `passed`. If you use `passed` in both places,
an incorrect edit to that function could also change the rule.

```sh
pear check main.pr --json
```

The search covers scores 0 through 100. Inspect `proofs[].status`,
`states`, `reachable`, `trace` and `reason`.

| Change | Result | Interpretation |
| --- | --- | --- |
| None | `proved` | 123 states: 1 `Answering`, 101 `Scored`, 21 `Completed`. |
| Change `passed` to `s >= 79` | `violation` | `Answering` → `Scored(79)` → `Completed(79)` breaks the rule. |
| Change `passed` to `s > 100` | `proved` | 102 states, **zero** `Completed`. No learner can finish. |
| Keep the original and run `pear check main.pr --proof-limit 2 --json` | `incomplete` | The limit prevents a complete search. No general guarantee follows. |

A safety proof does not guarantee progress. Inspect zero counts.
A violation gives a path, not necessarily the only path.
Removing the guard admits many failing scores. Do not require a specific
score such as 42 in that test.

Use `Bool`, `Unit` or bounded integer refinements for event inputs.
An unrestricted `Int` is too large to search.
Use pure functions and supported expressions in guards and properties.
Only `always` safety properties are supported. Unsupported expressions or
insufficient limits give `incomplete`. The default state limit is 100000.
See [finite verification](verification.md) for the exact limits.

Compare [the guarded model](../examples/model_guarded.pr),
[no guard](../examples/error_model_unguarded.pr),
[a changed threshold](../examples/error_model_threshold.pr),
[unreachable completion](../examples/model_unreachable.pr) and
[unbounded input](../examples/error_model_unbounded.pr).

## 10. Diagnostics

Use text to read a diagnostic. Use `--json` to process the same diagnostic
in a tool. Both commands below must fail because the input lacks a check:

```sh
pear check examples/error_score_input_try.pr
pear check examples/error_score_input_try.pr --json
```

This extract from `diagnostics` identifies `raw`:

```json
{
  "code": "P104",
  "file": "examples/error_score_input_try.pr",
  "range": [7, 17, 7, 20],
  "edit": "try Score.check(raw)",
  "review": true
}
```

Read the range as start line, start column, end line, end column.
Positions start at one. Columns count Unicode code points, not bytes.
The end is exclusive.

The [caller](../examples/error_score_input_try.pr) permits `RefinementError`,
so Pear suggests `try`. For [a caller without that permission](../examples/error_score_input.pr),
Pear suggests `match`. Fill in the error arm. Do not apply a placeholder
as a fix. Review the new error path and check the program again.
See [diagnostic output](tools.md#diagnostic-output).

## 11. Run and compile

Use `run` while you edit. Use `compile` when you need a separate artifact.
All modes use the same checked program. A required `violation` or `incomplete`
proof stops `check`, `run` and `compile` with nonzero status.

```sh
pear run examples/fibonacci.pr
pear compile examples/fibonacci.pr -o ./fib
./fib
pear compile examples/fibonacci.pr --target wasm -o fib.wasm
wasmtime fib.wasm
```

Each execution prints `55`. `run` uses LLVM ORC to compile user functions
on demand. It does not interpret source. Native compilation makes an executable.
WebAssembly uses `wasm-ld` and needs a WASI host with console output.
Test each artifact on its target. A successful link is not an execution test.

WebAssembly lacks live filesystem, network, process, `spawn`, `thread`, recording
capture and cryptographic operations. It reports capability errors.
An `async` call works, but all tasks share one worker. They take turns when they
wait. They do not calculate at the same time.
Replay can load saved data from a directory that the WASI host explicitly
opens for the program. This does not enable live Files calls.
See [LLVM backends](backends.md) and [command-line programs](cli-programs.md).

## 12. Checks after an edit

```sh
pear fmt main.pr
pear check main.pr
pear lint main.pr
```

`fmt` writes two spaces per block level. It preserves comments and meaning.
Use `--check` instead of writing in automation. A second format should
make no changes. `check` skips code generation. `lint` adds unused-import
warnings. Warnings alone do not fail the command.

If the file uses [annotations or macros](macros.md), inspect the generated
declarations with `pear expand main.pr`. Use `pear test main.pr` to run
its [`@test` functions](testing.md).

Without a path, `check`, `lint` and `fmt` select `.pr` files in the current
directory only. `run` and `compile` use `main.pr`, or the sole `.pr` file
if `main.pr` is absent. Use an explicit path in a directory with failing
examples. See [tools](tools.md), [unused imports](../examples/modules/lint_unused.pr)
and [format input](../examples/format_input.pr).

### Check what changed

Changing `passed` from `s >= 80` to `s >= 79` keeps its signature.
Pear can reuse a caller's type check. It must repeat the dependent
`QuizCompletion` proof. Check `reused` and `repeated` in the JSON report.
A matching source hash alone does not show that Pear skipped work.

Pear caches compiled functions in `llvm-artifacts` under the cache directory.
Keys include the checked code, target options, compiler and runtime identity
and transitive code dependencies. Fresh syntax node IDs alone do not force
a rebuild. A hit reuses the saved LLVM bitcode or object for that function.

ORC reuses LLVM bitcode, not machine code across runs.
Native and WebAssembly builds reuse objects but still link each output.
Keep the toolchain installed. See [cache tests](../crates/pear-backend/tests/support/cache.rs).
Measure startup and execution separately. Compare clean checks with one-line
edits. See [performance](performance.md) and the [benchmark method](../benchmarks/README.md).

## Secrets

A `Secret` holds a password, token or other private text. Environment variables
always arrive as Secrets. Output shows a label instead of the value:

```pear
import std.env as env

let token = try env.get("API_TOKEN")
log(token)                            // [env.API_TOKEN]
let header = "Bearer " + token.use()  // the real value
```

Only `.use()` returns the text. A Secret is not a String, so you cannot pass it to
a file, network or JSON call by accident. `+` accepts a Secret beside a
String but adds only the label. Pear and the editor report this as warning
`P602`, because the program may have meant `token.use()`. The warning does not
stop the build. See [Environment and secrets](standard-library.md#environment-and-secrets).

## Views

A `view` declares a part of a window. This section gives the syntax.
Start with [Build a user interface](ui.md) for examples and rules.

```pear
view Names(names: List[String]) {
  Column(gap: 8) {
    for name at i in names by name {
      Text((i + 1).to_string() + ". " + name)
    }
  }
}
```

| Form | Meaning |
| --- | --- |
| `view Name(...) { }` | Declare a component. Omit the return type. |
| `export view`, `cached view` | Share a view, or reuse its result while its inputs stay the same. |
| `Name(...) { }` in a view | Call a component and give it a child block. |
| `view { }` as an argument | Pass a block to a `View` parameter. |
| `fn() { }` as an `Action` argument | Pass code that runs on an event. |
| `view Name() uses Files { }` | Let the actions of the view use an effect. The build part cannot use it. |
| `for x at i in mut xs by key { }` in a view | Repeat rows. `at`, `mut` and `by` are optional. |

`view`, `cached`, `at` and `by` are not keywords. They have a special meaning
only in these forms. You can still use them as names.

## Required standard-library coverage

Choose the module for the operation. See the [standard library](standard-library.md)
for signatures, failure types, ownership and target limits.

| Need | Module |
| --- | --- |
| Read arguments, stream stdin or set the exit code | [`std.cli`](cli-programs.md) |
| Call a host-enabled C adapter | [`std.native`](cli-programs.md#call-a-native-library) |
| Run an executable or a shell command | [`std.process`](cli-programs.md#run-a-child-process) |
| Show a window with your own components | [`std.ui`](ui.md) |
| Use native GTK or AppKit controls | [`std.desktop`](standard-library.md#desktop) |
| Check an assertion in a test | [`std.testing`](testing.md) |
| Read or write text, list paths, create directories | [`std.files`](standard-library.md#filesystem) |
| Compare numbers, round or calculate a square root | [`std.maths`](standard-library.md#maths) |
| Make a request or manage a connection | [`std.net`](standard-library.md#net) |
| Sort, iterate, look up a key or convert bytes | [`std.data`](standard-library.md#data) |
| Read an environment variable | [`std.env`](standard-library.md#environment-and-secrets) |
| Keep a password or token out of output | [`std.secret`](standard-library.md#environment-and-secrets) |
| Parse or write JSON | [`std.json`](standard-library.md#json) |
| Build text or bytes from many parts | [`std.builder`](standard-library.md#builders) |
| Read or write a large file in parts | [`std.stream`](standard-library.md#stream-a-file) |
| Convert between characters and code points | [Code points](standard-library.md#code-points) |
| Read a clock, parse a time or wait | [`std.temporal`](standard-library.md#temporal), [DateTime](datetime.md) |
| Start a callback, join a task or use a lock | [`std.concurrency`](standard-library.md#concurrency) |
| Use standard cryptographic operations | [`std.crypto`](standard-library.md#crypto) |

A generic signature does not accept every type.
Numeric operations accept `Int`, `Nat` and `Float`.
Ordered library operations also accept `String` and `Bytes`.
Refinements can supply these inputs. `abs` returns the base numeric type
because a positive result need not satisfy a negative input rule.
An operation that copies members requires copyable members.
An owning container can still receive a valid transfer.

These requirements apply through function aliases, generic fields and
branches. Pear rejects conversions that would drop them.
Aliases of built-in functions keep their dispatch. ORC uses runtime
operations only for known built-ins, not for missing user functions.
