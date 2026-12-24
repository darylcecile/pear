# Write a command-line tool

Save this program as `args.pr`:

```pear
import std.cli as cli

for value in cli.args() {
  print("[" + value + "]")
}
```

Put `--` between the `pear run` options and the program arguments.
Quote each argument that contains spaces.

```sh
pear run args.pr -- "green pear" "" --json -- 🍐
```

The program writes these lines:

```text
[green pear]
[]
[--json]
[--]
[🍐]
```

`cli.args()` returns a new `List[String]` on each call.
It excludes the program name and the first `pear run` separator.
It keeps all later arguments in order. With no arguments, it returns `[]`.
Arguments must use UTF-8. In `pear run` and native programs, child tasks
get the same arguments.

## Run the sum example

The [sum tool](../examples/cli.pr) converts each argument to an `Int`.
The three runs below each print `42`.

```sh
pear run examples/cli.pr -- 20 -3 25

pear compile examples/cli.pr -o sum
./sum 20 -3 25

pear compile examples/cli.pr --target wasm -o sum.wasm
wasmtime sum.wasm 20 -3 25
```

Pass arguments directly to a compiled program. A `--` after `./sum` or
`sum.wasm` is a program argument.

## Output and exit status

`print` and `log` write a value and a newline to standard output.
Use `try` at script level to stop on an error. For example,
`pear run examples/cli.pr -- 20 bad` writes a `DataError` to standard
error. It does not print a partial sum.

Success returns `0`. An unhandled error returns `1` from the compiled
program or `4` from `pear run`. Invalid UTF-8 stops execution before the
script starts. `pear run` reports this as a command error (status `2`).
For [JSON output](tools.md#diagnostic-output), put `--json` before `--`.
Read the `stdout` and `stderr` fields in the report.

## Run a child process

Use `std.process.run` for an executable. Give each argument its own list
entry. Pear does not split spaces or interpret shell characters.

```pear
import std.process as process

let result = try process.run("printf", ["%s", "green pear"])
log(result.exit_code)  // 0
log(result.stdout)     // green pear
```

`try` handles a failure to start or collect the program. A nonzero exit
code is a result, not a `ProcessError`. Check `result.exit_code` and
`result.stderr` before you use the output.

Use `process.shell` only when you need shell syntax, such as a pipeline.
Pass a trusted command. Never add input from a user to the command string.

```pear
import std.process as process

let upper = try process.shell("printf pear | tr a-z A-Z")
log(upper.stdout)  // PEAR
```

Both calls wait for the child. To do other work while it runs, use
`spawn` in a `scope`. You do not need a separate process handle.

```pear
import std.process as process

scope {
  let child = spawn process.run("true")
  let output = try await child
  log(output.exit_code)  // 0
}
```

The default timeout is 30 seconds. For a different limit, use
`try process.run("pwd", timeout_ms: 5000)`.
See [child processes](standard-library.md#child-processes) for the limits.
