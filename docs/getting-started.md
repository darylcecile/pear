# Start with Pear

Write a `.pr` file. Use `pear check` to find errors and `pear run` to see
the result. You do not need a project file or a `main` function.

## Get the command

Choose one installation method:

- **Use a binary.** On Apple Silicon with macOS 15 or later, or on
  Ubuntu 24.04 x86_64, follow the
  [snapshot instructions](releases.md). Keep the complete bundle.
  This method does not need Rust.
- **Use Homebrew.** On Apple Silicon, [install from `main`](releases.md#homebrew-on-apple-silicon).
  Homebrew builds Pear and installs its dependencies.
- **Build from source.** Install Rust and Cargo, LLVM 20.1 development
  files with `llvm-config`, Clang 20 and the
  [native dependencies](releases.md#install). From the repository root, run:

```sh
cargo build --locked -p pear-cli -p pear-scheduler
export PATH="$PWD/target/debug:$PATH"
```

Make sure the system can load the LLVM shared library.
If LLVM is outside the default paths, set `LLVM_SYS_201_PREFIX` before
the build. See [backend tool paths](backends.md#tools).

```sh
command -v pear
pear --help
```

Look for `Pear — check and compile Pear source`. If you see a different
program, put the Pear directory first on `PATH`.

## Run a script

Use a new directory so that other source files cannot affect the example.

```sh
mkdir pear-demo
cd pear-demo
printf 'print("Hello")\n' > main.pr
pear check main.pr
pear run main.pr
```

The program prints `Hello`. `check` does not generate code.
`run` checks the program and uses LLVM ORC to compile functions on demand.

## Add a function

Replace the contents of `main.pr` with this program:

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

`fn` defines a function. `n: Nat` is a nonnegative integer.
`-> Nat` gives the result type. `var` lets the loop change `a` and `b`.
Each iteration reads both old values before it updates the pair.

```sh
pear fmt main.pr
pear check main.pr
pear run main.pr
```

Expect `55`. Change `fib(10)` to `fib(0)` and run it again.
The result is `0` because the loop does no work.

To see a diagnostic, change `var` to `let`. Run `pear check main.pr`.
Pear reports `P200` because the loop assigns new values to fixed names.
Restore `var` and `fib(10)` for the next steps.

## Build a program

To run the program without the compiler, build a native executable:

```sh
pear compile main.pr -o ./main
./main
```

To run it on a WASI host, install the
[WebAssembly tools](releases.md#optional-webassembly-support) first.
You need `wasm-ld`, a WASI sysroot, compiler builtins and a host such as Wasmtime.

```sh
pear compile main.pr --target wasm -o main.wasm
wasmtime main.wasm
```

Both executions should print `55`. If `check` succeeds but a build fails,
check the [target requirements](backends.md). A source check cannot test the
linker or host. Native and WebAssembly [capabilities differ](language.md#11-run-and-compile).

## Try the library

Pear bundles the [standard modules](standard-library.md#read-the-source).
Imports work outside a checkout. To run the included examples, go to the
repository root or the `share/pear` directory in the bundle.

```sh
pear run examples/beginner_values.pr
pear run examples/datetime_values.pr
```

The [value example](../examples/beginner_values.pr) shows how to clean text,
convert numbers and use `Int`, `Nat` and `Bool` methods.
Compare the first two lines. The cleaned text is `green pear`.
The original still has spaces and capital letters.
The [UTC example](../examples/datetime_values.pr) adds a day to 28 February 2024
and sets a meeting time. See [DateTime](datetime.md) for the date rules.

## Start two reads

This program reads a title and an author. It starts the second read before
the first one ends:

```sh
pear run examples/async/read_two.pr
```

Expect `The Moon`, then `Mia`. `async` starts a call without waiting for it.
`await` gets the result. Follow [Do two things at the same time](async.md) to
write this program and try three exercises.

## Try a user interface

Run each example separately:

```sh
pear run examples/ui/todos.pr
pear run examples/ui/terminal.pr
pear run examples/ui/desktop.pr
```

The todo window starts with three to-dos. Type a name and select **Add**.
Select a box to mark a to-do as done. Select **Remove** to delete it.
Read [Build a user interface](ui.md) to write your own window.

In the terminal, press **a** twice. Check for `Count: 2`. Press **q** to exit.
In the desktop window, select **Add** twice. Select **Quit** to exit.
These two examples use [the same counter functions](../examples/ui/counter.pr).
A window requires a display. See the [tools for each module](backends.md#tools).

## Next steps

- Learn [expressions and control flow](expressions.md) or choose a task
  in the [language reference](language.md).
- Start several calls with [`async` and `await`](async.md).
- Build a [command-line program](cli-programs.md) or a [service](services.md).
- Read [diagnostics and proof results](tools.md) or
  [check changes with an agent](agents.md).

To [test your code](testing.md), start with a small input and check the
output. To check the compiler itself, run the acceptance tests from the
source root with the native and WebAssembly tools installed:

```sh
cargo test -p pear-cli --test acceptance
```

These tests include the cases in the [example manifest](../examples/expected.json).
The manifest specifies expected outcomes. It does not record test results.
