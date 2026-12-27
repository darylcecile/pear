# Write tests in Pear

Import `assert` and `test` from `std.testing`. Put `@test` before a top-level function.
Use a description to tell the reader what the test checks.

```pear
import std.testing.{ assert, test }

fn passed(score: Nat) -> Bool {
  score >= 80
}

@test("A score of 80 passes")
fn threshold() {
  try assert(passed(80))
}

@test
fn below_threshold() {
  try assert(not passed(79), "A score of 79 must not pass")
}
```

A test needs a body. It takes no parameters or type parameters.
It returns `Unit`. You can omit `-> Unit`.
Use `@test` alone or give it one nonempty string literal. `@test("")` is invalid.
Without a description, the command shows the function name.

You can also use `import std.testing as t`. Then write `@t.test` and `try t.assert(...)`.
The runner selects only the `test` annotation from `std.testing`.
A local annotation with the same name does not register tests.

`assert` takes a `Bool` and an optional `String` message.
If the condition is false, it returns `Err(AssertionError(message))`.
The default message is `assertion failed`.
Use `try` to stop the test and report the error.
You can also return the result or use `match` to handle both cases.
If you save the result, handle it on each path before you replace it
or leave the block. Printing the result does not handle the error.

```pear
import std.testing.{assert, test}

@test
fn saved_result() {
  let outcome = assert(2 + 2 == 4)
  try outcome
}
```

Pear reports `P302` if you discard a result that can contain `AssertionError`.
This rule also applies to a helper that returns the result.
Pear infers `fails` for private functions.
For an exported test, import `AssertionError` and declare `fails AssertionError`.
Other errors that leave the test also cause a failure.

To test a window without a display, see [user interface tests](ui.md#test-without-a-display).

## Run the examples

```sh
pear test examples/testing
pear test examples/failing-tests/threshold.pr
pear test examples/testing examples/failing-tests --json
pear test examples/ui/accessibility.pr
```

The [first example](../examples/testing/pass.pr) has two passing tests.
The [second example](../examples/failing-tests/threshold.pr) fails on purpose.
The third command reports two passes and one failure. It exits with code 4.
The last command tests a [headless window](../examples/ui/accessibility.pr).

With no path, `pear test` uses the current directory.
It selects `.pr` files in each specified directory, not its subdirectories.
It sorts files by path and runs each test in source order.
An import does not select another file's tests.

Pear checks each test file and its required proofs before execution.
Each test runs in a fresh LLVM ORC context. Global initializers and imported
modules run as usual. Other script commands in the test file do not run.
Tests can change files. A new context does not undo these changes.
`pear run` does not call tests automatically.

`--json` writes one object. `tests` contains `total`, `passed`, `failed`,
and `results`. Each result includes the source location, name, description,
status, and captured output. The command continues after a test fails.
If it finds no tests, it exits with code 1.
See [Pear tools](tools.md) for the other exit codes and proof options.
