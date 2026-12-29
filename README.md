# Pear language proposals / draft

## Build and documentation

Use a [snapshot](docs/releases.md) on Apple Silicon (macOS 15 or later)
or Ubuntu 24.04 x86_64. On a Mac with Homebrew and Git access to this
repository, you can also build `main`:

```sh
brew tap darylcecile/pear https://github.com/darylcecile/pear.git
brew install --HEAD darylcecile/pear/pear
pear --version
```

To build from a checkout, install the Rust and LLVM toolchain described
in [Getting started](docs/getting-started.md). Then run:

```sh
cargo build --locked -p pear-cli -p pear-scheduler
target/debug/pear run examples/fibonacci.pr
```

- [Language reference](docs/language.md)
- [Do two things at the same time with `async`](docs/async.md)
- [Visual Studio Code extension](editors/vscode/README.md)
- [Values, operators, and control flow](docs/expressions.md)
- [Choose a tuple, struct or class](docs/language.md#03-structs-classes-and-prototypes)
- [Annotations and macros](docs/macros.md)
- [Write a command-line tool](docs/cli-programs.md)
- [Match text with regular expressions](docs/regex.md)
- [Build a service and an HTTP router](docs/services.md)
- [Build a user interface](docs/ui.md)
- [Write tests in Pear](docs/testing.md)
- [Write and check Pear with an agent](docs/agents.md)
- [Measure and improve performance](docs/performance.md)
- [Install a main snapshot](docs/releases.md)
- [Command-line tools](docs/tools.md)
- [LLVM backends](docs/backends.md)
- [Standard library](docs/standard-library.md)
- [Finite verification](docs/verification.md)
- [Proposal coverage and limits](docs/proposal-coverage.md)
- [Benchmark method](benchmarks/README.md)

The original proposal follows unchanged.
The coverage reference separates observed local tests from final acceptance.

## Language

### 01 · A script in one file

A script can contain one call: `print("Hello")`. Save the example below as `fibonacci.pr`. Braces define blocks. Indentation has no effect.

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

`fn` defines a function. `->` gives the result type. The last expression gives the result. `Nat` holds nonnegative integers. `repeat n` runs the block `n` times. Each update reads both old values before assignment. `let` prevents reassignment. `var` permits it.

[Gleam · Functions](https://tour.gleam.run/functions/functions/) · [Hylo · Values](https://www.hylo-lang.org/) · [Stefik & Siebert · Syntax](https://doi.org/10.1145/2534973) · [Python · Assignment](https://docs.python.org/3/tutorial/introduction.html#first-steps-towards-programming)

### 02 · Modules and names

Each module has its own namespace. Names stay private unless you use `export`. In `quiz.pr`, `Score` accepts integers from 0 to 100 inclusive.

```pear
module learning.quiz

export type Score = Int{ 0 <= self <= 100 }

export fn passed(s: Score) -> Bool {
  return s >= 80
}
```

In another file, `as` gives the module a short name.

```pear
import learning.quiz as quiz

log(quiz.passed(86))  // true
```

Named imports select exported names directly: `import std.files.{Files, FileError}` makes `Files` and `FileError` available without a module prefix. Unlike `as`, this imports individual exports, not an alias for the module. Section 05 uses this form.

[Gleam · Modules](https://tour.gleam.run/basics/modules/) · [Rust · Privacy](https://doc.rust-lang.org/book/ch07-02-defining-modules-to-control-scope-and-privacy.html)

### 03 · Objects from a prototype

A class defines fields and methods. An immutable prototype fixes all fields, including nested fields.

```pear
class Label {
  construct(name: Text, grams: Nat) { } // optional
  destruct() { } // optional
  fn bulk() -> Bool { grams >= 500 } // 'return' keyword optional
}

prototype small = Label("Anjou", 250)
let large = small with { grams: 750 }

large.bulk()  // true
small.grams   // 250
```

`let` fixes the name `large`. `with` creates an object of the same class with independent fields. The objects share no writable data. Pear selects the method at compile time.

For the standard library's `String`, the proposed `prototype String { ... }` form defines methods for all strings. `self` refers to the string receiving the call:

```pear
// Inside the standard library.
prototype String {
  fn replace(search: String, replacement: String) -> String {
    return string_replace_first(self, search, replacement)
  }
}

let name: String = "green pear"
log(name.replace("green", "ripe"))  // "ripe pear"
log(name)                          // "green pear"
```

`string_replace_first` stands for an internal runtime operation; its implementation is omitted here. In this example, `replace` replaces the first literal match and returns a string without changing `self`. Unlike `prototype small = ...`, which defines a reusable value, `prototype String { ... }` declares methods on an existing type. This is proposed syntax, not a working standard-library implementation. The draft's earlier `Text` name remains unchanged.

[MDN · String.prototype.replace](https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Global_Objects/String/replace)

[Kotlin · Copies](https://kotlinlang.org/docs/data-classes.html) · [MDN · Object.freeze](https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Global_Objects/Object/freeze)

## Safety

### 04 · Ownership and borrowing

Suppose `photo` holds an image. It is the image's **owner**: it is responsible for keeping the image alive. When the owner leaves its block or function, Pear automatically releases the image's memory, unless ownership has transferred elsewhere.

Passing the image to a function does not always mean giving it away. There are three choices:

| Call | What the function can do | Can you use `photo` afterwards? |
|---|---|---|
| `inspect(ref photo)` | Read the image without changing it. This is a **read-only borrow**. | Yes. You still own it. |
| `crop(mut photo)` | Borrow the image with exclusive permission to change it. This is a **mutable borrow**. | Yes. You still own the image, including any changes. |
| `store(take photo)` | Take ownership of the image. | No. That image no longer belongs to `photo`. |

A borrow does not copy the image or transfer ownership. `take` transfers ownership; it does not make a second image.

The function declaration states which permission it needs:

```pear
fn inspect(ref pic: Image)  // Read only.
fn crop(mut pic: Image)     // May change the borrowed image.
fn store(take pic: Image)   // Takes ownership.
```

Here is the same image going through those steps:

```pear
inspect(ref photo)  // Read it. You keep ownership.
crop(mut photo)     // Change it. You keep ownership.
inspect(ref photo)  // Read the changed image.

store(take photo)   // Give ownership to store.
inspect(ref photo)  // Compile error: photo no longer owns the image.
```

`inspect(ref photo)` means the same as `inspect(photo)`. Reading is the default, so `ref` is optional in declarations and calls.

**The safety rule:** several parts of the program can borrow an image for reading at the same time. But a `mut` borrow needs exclusive access: nobody else can read, change, or take ownership of that image while the mutable borrow is active. This prevents a reader from seeing data change underneath it.

Pear checks these rules at compile time and works out each borrow's last use. You do not need to return a borrow manually. In the example, each borrow ends before the next call. A borrow cannot remain active after its owner's image has been released.

After `take`, cleanup follows the new owner, not the old `photo` name. Pear has no garbage collector, `unsafe` blocks or raw pointers. Memory safety still depends on the compiler, runtime and host.

[Blood · Ownership](https://github.com/anomalyco/blood/blob/2d86f125dd1e9d284094880bbab0b320f85bddc7/docs/guide/ownership.md) · [Blood · Limits](https://github.com/anomalyco/blood/blob/2d86f125dd1e9d284094880bbab0b320f85bddc7/.github/SECURITY.md) · [Rust · Borrows](https://doc.rust-lang.org/book/ch04-02-references-and-borrowing.html)

### 05 · Effects and errors

An **effect** declares a set of operations that a provider must implement. An ordinary module groups names; it does not automatically become an effect.

Inside the standard-library module `std.files`, declare the `Files` effect explicitly. `FileError` is an exported error type defined separately in the same module.

```pear
module std.files

export effect Files {
  fn read(path: String) -> String fails FileError
  fn write(path: String, content: String) fails FileError
}
```

The declarations inside `effect` have no bodies. They define the available operations and their types; a provider supplies the implementations. `export` makes the effect available to other modules.

`uses` lists permitted effects, not modules. `fails` lists possible errors. Here, `readConfig` needs the `Files` effect and can fail with a `FileError`. Pear infers these lists for private functions and checks them for exported functions.

```pear
import std.files.{Files, FileError}

export fn readConfig(path: String) -> String uses Files fails FileError {
  return try Files.read(path)
}
```

The three keywords have separate roles:

- `import` makes the exported names `Files` and `FileError` available.
- `uses` declares that the function may call the effect's operations; it does not import the effect.
- `provide` selects the implementation of those operations, as shown below.

`T fails E` gives `Ok(T)` or `Err(E)`. Here, success contains the file's text; failure contains a file error. `try` extracts the successful value or passes the error to the caller, provided `fails` permits that error.

**Testing with saved results.** Instead of reading a real configuration file, a test can supply saved text. `Replay` is a proposed test-library provider that does this.

Suppose the recording `"config-test"` contains the result `"theme=dark"` for `Files.read("app.conf")`:

```pear
provide Files = Replay("config-test") {
  let config = try readConfig("app.conf")
  log(config)  // "theme=dark", without reading the real app.conf.
}
```

`provide` selects the implementation that handles `Files` calls inside the block, including the call inside `readConfig`. The function still runs; Replay supplies the recorded result instead of accessing the requested file.

If no matching result exists, Replay reports an error rather than falling back to a real file read. It does not create the recording; the recording format and capture command are not yet specified in this proposal.

[Blood · Effects](https://github.com/anomalyco/blood/blob/2d86f125dd1e9d284094880bbab0b320f85bddc7/docs/guide/effects.md) · [Koka · Effect types](https://koka-lang.github.io/koka/doc/book.html)

### 06 · Concurrent tasks

`scope { ... }` creates a **task group**. Execution cannot leave the block until every task started in that group has stopped, even if you did not explicitly `await` each one. This prevents tasks from continuing in the background after the block ends.

`spawn` starts a task. `await` waits for one task and gets its result. `scope` manages the group; it does not start tasks by itself.

Here, two configuration files can be read concurrently. Both tasks use the caller's `Files` implementation. If the caller selects Replay, both reads use saved results.

```pear
scope {
  let a = spawn readConfig("app.conf")
  let b = spawn readConfig("user.conf")

  let appConfig = try await a
  let userConfig = try await b
  log(appConfig)
  log(userConfig)
}

log("Both files loaded")  // Reached only if the scope succeeds.
```

If one task fails, the scope requests cancellation of the other. It waits for both to stop, then reports the failure that triggered cancellation. Pear rejects simultaneous writes to the same value.

[Blood · Tasks](https://github.com/anomalyco/blood/blob/2d86f125dd1e9d284094880bbab0b320f85bddc7/docs/guide/concurrency.md) · [Swift · Task groups](https://github.com/swiftlang/swift-evolution/blob/main/proposals/0304-structured-concurrency.md) · [Kotlin · Task failure](https://kotlinlang.org/docs/exception-handling.html#exceptions-aggregation)

## Verification

### 07 · A limit on each score

`Score` is a refinement type. The condition in `Int{ 0 <= self <= 100 }` permits integers from 0 to 100 inclusive. `self` is the value being checked. Pear rejects `passed(104)` at compile time. `Score.check(raw)` checks input at run time.

```pear
// Sample input: raw = 42
match Score.check(raw) {
  Ok(s) => passed(s)
  Err(reason) => false
}
```

`42` is a valid score but below the passing score of 80. `match` must handle `Ok` and `Err`. A missing branch stops the build. Pear removes a check only if it proves the rule.

[Blood · Refinements](<https://blood-lang.org/refinements.blood.txt>) · [LiquidHaskell · Logic](<https://ucsd-progsys.github.io/liquidhaskell-tutorial/Tutorial_02_Logic.html>) · [Kujo · Validation](<https://kujolang.ai/examples/structured-output/>)

### 08 · When can you continue after a quiz?

A learning app lets you continue to the next lesson only after scoring at least 80 on a quiz.

`state QuizAttempt` tracks one attempt: answering questions, receiving a score, then completing the quiz. The app calculates the score; `Submit` records it.

```pear
state QuizAttempt {
  start Answering

  // Submitting records the score.
  Answering on Submit(s: Score) -> Scored(s)

  // Continue is allowed only with a passing score.
  Scored(s) on Continue if passed(s) -> Completed(s)
}
```

Read a rule as **current stage → requested action → next stage**. `on` names the action, `if` gives its condition, and `->` names the next stage. `s` holds the score; `passed(s)` checks `s >= 80`.

```text
Score 86: Answering --Submit(86)--> Scored(86) --Continue--> Completed(86)
Score 42: Answering --Submit(42)--> Scored(42) --Continue--> refused; still Scored(42)
```

If the compiler knows an attempt is still `Answering`, it rejects `Continue`: you need a score first. These rules track progress; the app still handles displaying questions and lessons.

For an attempt already in `Scored`, handle both possible outcomes:

```pear
match Continue(take attempt) {
  Ok(completed) => log("You can continue to the next lesson")
  Err(scored) => log("You need at least 80 to continue")
}
```

`Ok(completed)` gives you the completed attempt. On refusal, `Err(scored)` returns ownership of the unchanged scored attempt. The `if passed(s)` condition is the guard: removing it would let any score through.

[P · State machines](<https://p-org.github.io/P/manual/statemachines/>) · [Rust · Match](<https://doc.rust-lang.org/book/ch19-01-all-the-places-for-patterns.html>)

### 09 · Can a low score pass?

The model checker checks the `QuizAttempt` rules for every score from 0 to 100. The model specifies `80` separately to detect errors in `passed` after edits.

```pear
model QuizCompletion for QuizAttempt {
  always Completed(s) implies s >= 80
}
```

Illustrative checker output:

```text
Before (without guard): violation
Answering → Scored(42) → Completed(42)

After (with guard): proved, 123 states
1 Answering + 101 Scored + 21 Completed
```

This rule says that no attempt can reach `Completed` with a score below 80. It does not prove that anyone can complete the quiz. If the guard blocks everyone, the rule still holds. A complete search then shows `0 Completed (unreachable)`.

If a limit stops the search, `incomplete` gives no general guarantee.

[Blood · Model checker](<https://github.com/anomalyco/blood/blob/v0.0.19/pkg/verify/README.md>) · [TLA+ · Invariants](<https://lamport.azurewebsites.net/tla/tutorial/session6.html>) · [IBM · Vacuity](<https://research.ibm.com/publications/efficient-detection-of-vacuity-in-temporal-model-checking>)

## Compiler

### 10 · One error, two formats

People and agents get the same error and edit. Pear suggests `try` only if the caller permits this error. Otherwise, it suggests `match` from proposal 07.

```text
P104  quiz.pr:16:8
passed(raw)
       ^^^
Expected Score. Found Int.
Rule: quiz.pr:3  (0 to 100)
Replace raw with:
try Score.check(raw)
```

This `pear check --json` extract uses one-based positions. The end is exclusive. Review the new error path.

```json
{
  "code": "P104",
  "file": "quiz.pr",
  "range": [16, 8, 16, 11],
  "edit": "try Score.check(raw)",
  "review": true
}
```

[Rust · Diagnostics](<https://rustc-dev-guide.rust-lang.org/diagnostics.html>) · [Rust · JSON](<https://doc.rust-lang.org/rustc/json.html>) · [Rust · Propagation](<https://doc.rust-lang.org/book/ch09-02-recoverable-errors-with-result.html>)

### 11 · Run or compile a script

All modes use the same type, ownership and proof checks. LLVM receives the same checked program.

```sh
pear run fibonacci.pr
pear compile fibonacci.pr
pear compile fibonacci.pr --target wasm
```

`run` uses the LLVM ORC just-in-time (JIT) compiler. It compiles functions on demand. `compile` creates a native executable. WebAssembly uses `wasm-ld` and needs host console output.

All three must print `55`. Measure startup and execution times separately.

[LLVM · JIT](<https://llvm.org/docs/ORCv2.html>) · [LLVM · Native](<https://llvm.org/docs/tutorial/MyFirstLanguageFrontend/LangImpl08.html>) · [LLD · WebAssembly](<https://lld.llvm.org/WebAssembly.html>)

### 12 · After each edit

Track dependencies for each check, proof and compiled function. A new function body can change a proof without changing the function type.

```text
Edit: passed now accepts 79.
Reuse: caller type checks.
Repeat: the QuizCompletion proof.
Result: Completed(79) breaks the rule.
```

```sh
pear check
pear lint
pear fmt
```

`check` skips code generation. `lint` reports unused imports. `fmt` uses two spaces per level. Time a clean build and a one-line edit.

For required proofs, `check`, `run` and `compile` stop with nonzero status on `violation` or `incomplete`. `pear check --json` distinguishes these results.

[Rust · Incremental builds](<https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html>) · [Why3 · Proofs](<https://why3.org/doc/manpages.html#obsolete-proofs>) · [Go · Format](<https://go.dev/blog/gofmt>) · [Rust · Clippy](<https://doc.rust-lang.org/stable/clippy/>)
