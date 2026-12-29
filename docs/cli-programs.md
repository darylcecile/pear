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

## Stream standard input

Use `read_line` for UTF-8 records. This filter copies lines without changing
their endings and returns status `4` for empty input.

```pear
import std.cli as cli
import std.terminal as term

try cli.set_exit_code(4)
while true {
  let line = try cli.read_line()
  if line.is_empty() { break }
  try term.write(line)
  try cli.set_exit_code(0)
}
```

The empty string means EOF. A blank line contains `\n` or `\r\n`.
A final line need not have a newline. Invalid UTF-8 consumes the line and
returns `CliError`. Lines over 16 MiB, including the ending, return `CliError`
without consuming the buffered prefix. Switch to byte reads for long records.

`try cli.read_stdin()` returns up to 65536 bytes as `Bytes`. Set a different
limit with `try cli.read_stdin(4096)`. The range is 1 byte through 16 MiB.
A pipe can return fewer bytes immediately. Stop only when `len(chunk) == 0`.
Chunks may split UTF-8 characters. Pass bytes directly to a streaming parser
instead of decoding each chunk separately.

Both calls block for input, use the same buffer and require the main task.
I/O errors return `CliError`. Do not mix buffered input with terminal keys.
In normal `pear run` mode, programs importing `std.cli` stream stdout even
through pipes. `--json` captures the complete output for the final report.

## Output and exit status

`print` and `log` write a value and a newline to standard output.
Use `try cli.write_stderr("missing file\n".bytes())` for an error message.
`cli.write_stdout` writes exact bytes, such as an image or text without a newline.
Each call flushes, so join small parts with a
[builder](standard-library.md#builders) first.

Read settings with [`std.env`](standard-library.md#environment-and-secrets).
Use `try` at script level to stop on an error. For example,
`pear run examples/cli.pr -- 20 bad` writes a `DataError` to standard
error. It does not print a partial sum.

Success returns `0` by default. `try cli.set_exit_code(42)` selects a status
from 0 through 255 in the main task. The last successful setting wins. It does
not stop the program or skip cleanup. Out-of-range values return `CliError`.
`pear run`, native executables and WASI commands honor the selected status.
An unhandled error overrides it and returns `1` from the compiled
program or `4` from `pear run`. Invalid UTF-8 stops execution before the
script starts. `pear run` reports this as a command error (status `2`).
For [JSON output](tools.md#diagnostic-output), put `--json` before `--`.
Read the `stdout` and `stderr` fields in the report. Use
`execution.runtime_failed` to distinguish an error from a chosen nonzero status.

## Call a native library

Use `std.native` with a trusted C adapter. For example, the
[libjq adapter](../examples/native/compact.c) compacts one JSON value per
line. It is not a full `jq` implementation. See [compact.pr](../examples/native/compact.pr):

```pear
import std.cli as cli
import std.data as data
import std.native as native

while true {
  let line = try cli.read_line()
  if line.is_empty() { break }
  let result = try native.call("JQ", "compact", line.bytes())
  log(try data.text(result))
}
```

With the libjq development headers and library installed, run from the checkout:

```sh
cc -O2 -shared -fPIC -Iruntime examples/native/compact.c -ljq -o compact.so
printf '{ "n": 1 }\n[ 2, 3 ]\n' | PEAR_NATIVE_JQ="$PWD/compact.so" pear run examples/native/compact.pr
```

Set the same environment variable when running a compiled executable, not
when compiling it. On macOS use `-dynamiclib` instead of `-shared`. Installed
toolkits include [pear_native.h](../runtime/pear_native.h) under `share/pear/runtime`.

**Only enable adapters you trust.** Their code and dependencies run in the
process with its full privileges, including during loading. Pear does not
check C memory safety. The host maps each library name (1 to 63 uppercase
ASCII letters, digits or underscores) to an absolute path in `PEAR_NATIVE_NAME`.
Pear resolves only `pear_native_v1`, not arbitrary function signatures.
It reuses the handle for that execution and releases it after cleanup.

The adapter must validate the operation and input. The operation is a nonempty
NUL-terminated string without embedded NUL. Input bytes have an explicit length.
Do not retain arguments. Call `reply` exactly once on the calling thread with
at most 16 MiB, then return zero. Pear copies the bytes before `reply` returns.
Return a nonzero status for failure. Loading failures, bad replies and adapter
errors produce `NativeError`. Calls are synchronous and main-task only.
WASI returns `NativeError` without loading a library.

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

Both calls wait for the child. To do other work while it runs, put `async`
before the call. You do not need a separate process handle.

```pear
import std.process as process

let child = async process.run("true")
log("The command started")
let output = try await child
log(output.exit_code)  // 0
```

The default timeout is 30 seconds. For a different limit, use
`try process.run("pwd", timeout_ms: 5000)`.
See [child processes](standard-library.md#child-processes) for the limits.
