# Pear standard modules

The public standard library is written in Pear.
These files define its signatures, errors, effects, and executable bodies.
The compiler parses, checks, and compiles them like other modules.
`pear_runtime::standard_sources()` embeds them in the compiler, so loading a
standard module does not depend on the working directory or a checkout.

| Source | Native boundary |
| --- | --- |
| [`std.cli`](std/cli.pr) | Arguments, streamed standard input and program exit status |
| [`std.native`](std/native.pr) | Host-enabled C adapters on Linux and macOS |
| [`std.terminal`](std/terminal.pr) | Flushed output, terminal dimensions and single-character input |
| [`std.desktop`](std/desktop.pr) | Owned native windows, layouts, controls and events on GTK 3 or AppKit |
| [`std.process`](std/process.pr) | Direct child commands and explicit shell execution on Linux and macOS |
| [`std.testing`](std/testing.pr) | None. Assertions use ordinary Pear errors. |
| [`std.regex`](std/regex.pr) | Compile a pattern, search text and extract fields |
| [`std.files`](std/files.pr) | `Files` effect; default POSIX and C provider |
| [`std.maths`](std/maths.pr) | Checked integers and system libm |
| [`std.net`](std/net.pr) | libcurl HTTP/HTTPS and POSIX TCP sockets |
| [`std.data`](std/data.pr) | Owned collections and iterators |
| [`std.env`](std/env.pr) | Read-only environment variables, returned as Secrets |
| [`std.secret`](std/secret.pr) | Private storage, redacted output and wiping on drop |
| [`std.json`](std/json.pr) | JSON parsing, writing and typed access |
| [`std.builder`](std/builder.pr) | A growable text and byte buffer |
| [`std.stream`](std/stream.pr) | Buffered file reads and writes |
| [`std.temporal`](std/temporal.pr) | Host clocks and UTC conversion |
| [`std.concurrency`](std/concurrency.pr) | POSIX threads and shared locks |
| [`std.crypto`](std/crypto.pr) | OpenSSL |

[`prelude.pr`](prelude.pr) is loaded automatically. It defines useful, non-mutating
`Int`, `Nat`, `Bool`, and `String` methods with ordinary `prototype` syntax.
It also keeps the compatible `string_replace_first` function. Primitive storage
remains native.

The prelude also defines the `DateTime` class and the `datetime`,
`datetime_now`, `datetime_utc`, and `datetime_from_unix_milliseconds` factories.
Use these names without imports. DateTime methods return new UTC values.
Calendar conversion uses `std.temporal.parts` and `from_parts`, with years
0000–9999 and strict `TimeError` results for invalid dates. The raw
`DateTime(Int)` constructor stores milliseconds without validation; use a
factory to validate input. See the [DateTime example](../examples/datetime_values.pr).
Public prelude declarations are implicit defaults; local declarations and
explicit imports can shadow them.

Start with numeric predicates, `min`, `max`, `clamp`, and `to_string`.
Use `Bool.negated`, `to_int`, and `to_nat` for explicit Boolean conversions.
String methods include `length`, `is_empty`, `contains`, `starts_with`,
`ends_with`, `trim`, `split`, `repeated`, and ASCII case conversion.
Checked numeric conversions and strict String parsers return `DataError` on
invalid input or range overflow. Reversed clamp bounds return `MathError`.
Use `try` to propagate these errors or `match` to handle them.
See the [beginner example](../examples/beginner_values.pr) and the
[complete method contracts](../docs/standard-library.md).

String length counts Unicode scalar values, not bytes or grapheme clusters.
Trimming removes ASCII whitespace only. ASCII case conversion preserves all
non-ASCII text. Splitting uses a nonempty literal separator and keeps empty
fields. Zero repetitions produce an empty String. All methods leave the
receiver unchanged.

Use `#runtime.bindings.net` in the bundled network module to bind `runtime`.
Use `as` to select another local name, as in the prelude.
The compiler reserves these directives for the exact bundled sources.
The internal `pear.runtime.*` identifiers are not importable modules.
`pear_runtime::signatures()` describes this internal boundary, not the public
library. Public wrappers remain compiled functions, including when stored in
variables. Native operation dispatch cannot replace their bodies.

Numeric, ordered, copyable, and collection requirements are inferred from
wrapper bodies. They remain attached to callable types through generic wrappers
and aliases. Transparent `thread` and `join` wrappers preserve the caller's
task group and capture loans. Resource representation and destruction remain
native.

See [the API reference](../docs/standard-library.md).
`smoke.pr` exercises pure operations through compiled Pear code.
The C test driver tests OS operations with local fixtures.
It does not require an external server.
