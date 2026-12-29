# Pear tools

## Commands

```sh
pear check main.pr
pear check main.pr --json
pear expand main.pr --json
pear test tests
pear run main.pr
pear run main.pr -- "green pear" --verbose
pear compile main.pr --target native -o ./main
pear compile main.pr --target wasm -o main.wasm
pear lint main.pr
pear fmt main.pr
pear fmt main.pr --check
pear fmt main.pr --stdout
```

`check` checks the expanded source. It does not build an executable.
`expand` also shows [generated declarations](macros.md#inspect-the-result).
Neither command runs the program.
`test` runs [annotated tests](testing.md) with LLVM ORC.
`run` uses LLVM ORC.
`compile` uses LLVM and produces the selected target.
These commands use the same type, ownership, effect and required-proof checks.
`lint` adds unused-import warnings. Warnings alone do not fail the command.

`fmt` writes two-space indentation.
It parses the source but does not require successful type or proof checks.
`--check` reports whether formatting must change. It does not write the file.
`--stdout` prints one formatted source file. It does not write the file.

With no path, `check`, `expand`, `test`, `lint`, and `fmt` use `.pr` files in the current directory.
They do not search subdirectories.
With no path, `run` and `compile` use `main.pr`.
If `main.pr` does not exist, they require one `.pr` file in that directory.
Use `-I DIR` to add a module search directory.
With `pear run`, put program arguments after `--`.
Read them with [`std.cli.args()`](cli-programs.md).

## Proofs and saved results

```sh
pear check main.pr --proof-limit 100000
pear check main.pr --cache-dir .pear-cache
pear check main.pr --no-cache
```

The proof limit must be positive.
The default is 100000 states.
A required `violation` or `incomplete` proof stops check, run and compile.
An incomplete search is not a proof.
A proved property can still have unreachable stages.

The default cache directory is `.pear-cache`.
The cache keeps checked queries and proof results.
Reuse means that the compiler loaded a result instead of doing that work.
A body edit can repeat a dependent proof without repeating a caller type check.
`--no-cache` disables check-result reads and writes.
Backend build files can still use the build directory.

## Diagnostic output

`--json` writes one JSON object to standard output.
It includes `ok`, `exit_code`, `diagnostics`, `proofs`, `reused`, and `repeated`.
Program output is in `stdout` and `stderr`.
A compile result has `artifact` with `format_version`, `path`, `target` and
`llvm_ir`. See the [artifact fields](backends.md#compile).
A run result has `execution`, including separate backend timers.
`expand` adds `expansions` for the annotations it checks.
`test` adds `tests` with counts and individual results.
See the [agent guide](agents.md) for a complete edit cycle.

Each diagnostic has `code`, `message`, `severity`, `file`, and `range`.
The four range numbers are start line, start column, end line, and end column.
Lines and columns start at one.
The end position is exclusive.
Text and JSON output use the same diagnostic.
Review each suggested edit before application.

Each proof has a `status`: `proved`, `violation`, or `incomplete`.
It also has a name, state count, stage counts, trace, reason, and required flag.
Do not infer proof success from an empty diagnostic list.

| Exit code | Meaning |
| --- | --- |
| 0 | The command succeeded. |
| 1 | Source or a required proof failed, no tests were found, or formatting must change. |
| 2 | Command arguments or source selection are invalid. |
| 3 | A tool or file operation failed. |
| 4 | The program or a test failed during execution. |

`pear run` also passes through a [program-selected exit code](cli-programs.md#output-and-exit-status)
from 0 through 255. In JSON, `execution.runtime_failed` is false when the
program completed normally, even if it selected a nonzero code.

## Backend tools

Use `LLVM_SYS_201_PREFIX` when building against LLVM outside the normal paths.
Set its value to the directory that contains LLVM `bin`, `lib`, and `include`.
Add the LLVM `bin` directory to `PATH`.
The host must be able to load the LLVM shared library.

The backend supports these overrides:

| Variable | Tool |
| --- | --- |
| `PEAR_CLANG` | Clang executable for the C runtime and native links |
| `PEAR_LLVM_LIBRARY` | LLVM shared library |
| `PEAR_WASM_LD` | WebAssembly linker |
| `PEAR_WASI_SYSROOT` | WASI system headers and libraries |
| `PEAR_WASM_HOST` | Acceptance-test host executable; takes the module path |

Use `-O 0` through `-O 3` to select optimization.
Use `--debug` for backend debug information.
Target support depends on host capabilities.
Unsupported operations must fail explicitly.

## Verification and measurements

```sh
bash .groundwork/scripts/check-cli.sh
bash .groundwork/scripts/check-benchmarks.sh
```

The CLI check saves each source, command, output and assertion.
It runs the manifest, proof gates and all three Fibonacci targets.
The benchmark check saves repeated samples and correctness results.
See [Benchmarks](../benchmarks/README.md) for the measurement boundaries.

## Record and replay effects

```sh
pear run main.pr --record recording.json
```

The recorder saves actual effect calls and results.
It does not create expected values.
The CLI adds `.json` if the name does not already end with `.json`.
The program still does live I/O during capture.
Recording does not undo file changes.

Use the saved results in another program:

```pear
import std.files.{Files, FileError}

provide Files = Replay("recording.json") {
  log(try Files.read("app.conf"))
}
```

The recorded effect, operation and arguments must match.
A missing call, missing provider, malformed recording or wrong result type
stops execution before `try` or `match` can receive a value.
These failures do not become domain errors. They do not use live I/O.
A child task preserves this failure through `await` and scope joining.
A valid recorded domain error, such as `std.files.FileError`, remains catchable.
The recording uses version 1:

```json
{"version":1,"calls":[{"effect":"std.files.Files","operation":"read","arguments":["app.conf"],"result":{"Ok":"saved text"}}]}
```

Captured file errors use
`{"Err":{"type":"std.files.FileError","fields":{"message":"..."}}}`.
Each captured object includes all its declared fields.
Error names must be canonical. The short name `FileError` is rejected.
The Files operations `read`, `write`, `exists`, `list`, `remove`, and `mkdir`
have serializable results.
The recorder synchronizes concurrent calls.
It includes effect calls from global destructors before it saves the file.
Open, save and unsupported-value failures stop the run with nonzero status.
Opaque resources cannot be replaced with invented saved handles.

Recordings can contain file content and arguments.
Review a recording before you share it.
