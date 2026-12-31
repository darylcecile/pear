# Standard library

Use a `std` module for a specific task. Import the module to qualify calls.
Import a name when the module name adds no useful information.
You can use the methods in the prelude without an import.

## Read the source

| Area | Pear source |
| --- | --- |
| Int, Nat, Bool, String, and DateTime values | [prelude.pr](../stdlib/prelude.pr) |
| Program arguments, standard input and exit status | [cli.pr](../stdlib/std/cli.pr) |
| Native library calls | [native.pr](../stdlib/std/native.pr) |
| Terminal input and output | [terminal.pr](../stdlib/std/terminal.pr) |
| Windows from declarative views | [ui.pr](../stdlib/std/ui.pr) |
| Native windows and controls | [desktop.pr](../stdlib/std/desktop.pr) |
| Child processes | [process.pr](../stdlib/std/process.pr) |
| Test assertions | [testing.pr](../stdlib/std/testing.pr) |
| Regular expressions | [regex.pr](../stdlib/std/regex.pr) |
| Filesystem and the Files effect | [files.pr](../stdlib/std/files.pr) |
| Maths and generic functions | [maths.pr](../stdlib/std/maths.pr) |
| Network resources | [net.pr](../stdlib/std/net.pr) |
| Data and collections | [data.pr](../stdlib/std/data.pr) |
| Environment variables | [env.pr](../stdlib/std/env.pr) |
| Secrets | [secret.pr](../stdlib/std/secret.pr) |
| JSON | [json.pr](../stdlib/std/json.pr) |
| Text and byte building | [builder.pr](../stdlib/std/builder.pr) |
| File streams | [stream.pr](../stdlib/std/stream.pr) |
| Time | [temporal.pr](../stdlib/std/temporal.pr) |
| Tasks and locks | [concurrency.pr](../stdlib/std/concurrency.pr) |
| Secure-library operations | [crypto.pr](../stdlib/std/crypto.pr) |

Start with `module`, `import`, and `export fn` in `maths.pr`.
Read `files.pr` for an effect declaration and a function that uses it.
Read `prelude.pr` for primitive type prototypes and their `self` receiver.
String storage remains native. Its public methods are Pear functions.
Only bundled sources can use [runtime bindings](macros.md#runtime-bindings).
Applications use the public `std.*` modules and String methods.

The compiler embeds these source files when it is built.
An installed CLI does not need a `stdlib` directory in the working directory.
The sources keep stable `stdlib/` diagnostic paths.
Changing a library body changes its checked and compiled cache inputs.
Public function values call the same compiled bodies as direct calls.

Import a module with an alias. For example:

```pear
import std.maths as maths
log(try maths.sqrt(9.0))
```

`Text` is an alias for `String`.
An omitted parameter mode means `ref`.
`mut` permits a change to the caller's value.
`take` transfers its owner.
`T fails E` returns `Ok(T)` or `Err(E)`.
The tables below show the success type and the error type separately.

## Program arguments and tests

`std.cli.args() -> List[String]` returns the program arguments in order.
It omits the program name. See [Write a command-line tool](cli-programs.md).

Use these calls in the main task, except where noted. Each can fail with `std.cli.CliError`.

| Call | Result |
| --- | --- |
| `cli.read_stdin(limit: Nat = 65536) -> Bytes` | Read up to `limit` bytes (1 through 16777216). A short read is not EOF. |
| `cli.read_line() -> String` | Read one UTF-8 line, including its line ending if present. Limit: 16 MiB including the ending. |
| `cli.write_stdout(data: Bytes)`, `cli.write_stderr(data: Bytes)` | Write exact bytes with no newline, then flush. Any task can call these. |
| `cli.set_exit_code(code: Nat)` | Set the status for normal completion to 0 through 255. Execution continues. |

Both readers return an empty value at EOF. They share a buffer. See
[streaming](cli-programs.md#stream-standard-input) for error and buffering rules.

Use `import std.testing.{assert, test}`. Put `@test` before a test function.
`std.testing.assert(condition: Bool, message: String = "assertion failed")`
returns `Unit` or fails with `std.testing.AssertionError`.
Use `try assert(condition)` to report failure to the [test runner](testing.md).

## Native libraries

`std.native.call(library: String, operation: String, input: Bytes) -> Bytes`
fails with `std.native.NativeError`. It calls a trusted, host-enabled
[C adapter](cli-programs.md#call-a-native-library) from the main task on Linux
and macOS. WASI reports a capability error. This is not a sandbox.

## Terminal

Use `import std.terminal as term`. Each operation can fail with `TerminalError`.

| Call | Result |
| --- | --- |
| `term.write(text)` | Write the text immediately. Do not add a newline. |
| `term.size()` | Get `Size` with `columns` and `rows` in character cells. |
| `term.read_key()` | Wait for one Unicode scalar. Return it as a `String`. |

```pear
import std.terminal as term
try term.write("Press a key: ")
let key = try term.read_key()
try term.write("\n")
```

Read keys in the main task. The runtime temporarily disables line input,
echo and signal keys. It restores the settings before it returns or reports
an input error. An arrow key can send more than one character.
Input requires a terminal. Unknown dimensions and invalid UTF-8 cause errors.
`write` sends control characters unchanged. Filter untrusted text before display.
See [the terminal counter](../examples/ui/terminal.pr).

## User interface

Use `std.ui` for most windows. You describe the window in a `view`,
and Pear updates it when your data changes. Pear draws the widgets itself.

```pear
import std.ui as ui

view Hello() { Heading("Hello") }

try ui.run("Hello", view { Hello() })
```

Use [`std.desktop`](#desktop) if you need GTK or AppKit controls. There, your
code creates each control and changes it after each event.

See [Build a user interface](ui.md) for widgets, state, styles, accessibility and tests.

## Desktop

Use `import std.desktop as desk`. Use the main task for all window operations.
Each call can fail with `DesktopError`. A window has one owner.
Window handles do not expose native pointers.

```pear
import std.desktop as desk

var window = try desk.open("Example")
let label = try desk.label(mut window, "Ready")
let save = try desk.button(mut window, "Save")
while true {
  let event = try desk.next_event(mut window)
  if event.closed() { break }
  if event.control == save {
    try desk.set_text(mut window, label, "Saved")
  }
}
try desk.close(mut window)
```

`open(title, width: 480, height: 360)` creates a window.
`next_event` shows it and waits for input. `close` releases the window
and its controls. Leaving the owner's scope also releases the window.
Operations after release fail.

Each constructor below takes `mut window` first and returns a `Nat` ID.
Use the ID only in that window. The optional `parent` defaults to `0`,
the root column. Pass a layout ID to put a control inside that layout.

| Constructor after `mut window` | Input event |
| --- | --- |
| `label(text)` | None |
| `button(text)` | Button activation |
| `text_field(text: "")` | `event.text` contains the new text. |
| `checkbox(text, checked: false)` | `event.value` is `1` for checked or `0` for clear. |
| `slider(minimum, maximum, value)` | `event.value` is the selected number. |
| `dropdown(items, selected: 0)` | `event.value` is the selected index, starting at `0`. |

Use `row`, `column` or `grid` for a layout. For example,
`try desk.grid(mut window, 2, gap: 8, padding: 16)` creates two columns.
The default gap is 8. The default padding is 0.
`scroll` accepts one child. Use a column inside it for multiple controls.

`event.control` identifies the control. A window close event has ID `0`.
Use `set_text` for labels, buttons, text fields and checkbox captions.
Use `set_value` for checkboxes, sliders and drop-down lists.
Both operations update the existing control without sending an input event.
Invalid IDs, parents, ranges and selections cause errors. Text cannot contain NUL.
Window dimensions and grid column counts must be from 1 to 32767.
Slider values must be in range. The maximum must exceed the minimum
and cannot exceed 2147483647.

See [the desktop counter](../examples/ui/desktop.pr) and
[platform requirements](backends.md#tools). Terminal and desktop operations
use the host directly. They are not recorded or replayed as `Files` effects.
For a browser interface, use [HTTP routes](services.md).

## Child processes

| Call | Action |
| --- | --- |
| `process.run(program: String, args: List[String] = [], timeout_ms: Nat = 30000)` | Start the executable directly. Use a path or a name on `PATH`. |
| `process.shell(command: String, timeout_ms: Nat = 30000)` | Run trusted shell code with `/bin/sh`. |

Both calls return `process.Output` or fail with `process.ProcessError`.
`exit_code: Int` is the exit status or the negative signal number.
`stdout: String` and `stderr: String` keep the original line endings.

The child inherits the working directory and environment. Its standard input
is empty. Pear captures up to 8 MiB of UTF-8 output across both streams.
A missing program, an empty program name, a NUL in an argument, invalid
UTF-8, excess output or a timeout gives `ProcessError`. Use a positive
timeout in milliseconds. On timeout or task cancellation, Pear stops the
child's process group and waits for the child.

Use macOS on Apple Silicon or Linux with glibc 2.34 or later.
WASI returns a capability error. These commands run on the host. Replay does not replace
them. See [examples](cli-programs.md#run-a-child-process).

## Regular expressions

Use `String.contains` to find fixed text. Use `std.regex` to match a pattern.
For example, accept a product code with two letters and one or more digits:

```pear
import std.regex as regex

let code = try regex.compile("^[A-Z]{2}([0-9]+)$")
log(regex.is_match(code, "AB42"))   // true
log(regex.is_match(code, "AB42x"))  // false
```

`compile(pattern: String)` returns a `Regex` or fails with `RegexError`.
`is_match(regex: Regex, text: String)` returns a `Bool`.
By default, it searches the text. Use `^` and `$` to check the complete string.
Use `try regex.captures(code, "AB42")` to get a `List[Capture]`.
Entry `0` contains `AB42`. Entry `1` contains `42`. No match gives an empty list.
See [regular expressions](regex.md) for the supported syntax and limits.

## Value methods

The prelude supplies these methods without an import.
Each method returns a value. It does not change its receiver.
Use `try` or `match` when a method can fail.
See the executable [beginner example](../examples/beginner_values.pr).

| Type | Methods | Result |
| --- | --- | --- |
| `Int`, `Nat` | `is_zero()`, `is_positive()`, `is_even()`, `is_odd()` | `Bool` |
| `Int` | `is_negative()` | `Bool` |
| `Int`, `Nat` | `min(other)`, `max(other)` | The same numeric type |
| `Int`, `Nat` | `clamp(minimum, maximum)` | The same numeric type; fails `std.maths.MathError` |
| `Int`, `Nat`, `Bool` | `to_string()` | `String` |
| `Int` | `to_nat()` | `Nat`; fails `std.data.DataError` |
| `Nat` | `to_int()` | `Int`; fails `std.data.DataError` |
| `Bool` | `negated()` | `Bool` |
| `Bool` | `to_int()`, `to_nat()` | `Int` or `Nat` |

`min`, `max`, and `clamp` take arguments of the receiver's type.
Clamp limits the result to the inclusive bounds.
Reversed bounds return `Err(MathError)`.
Negative odd integers satisfy `is_odd()`.
These predicates and bounds methods do not negate the receiver.
They work at both numeric extremes.

`Int` ranges from -9223372036854775808 to 9223372036854775807.
`Nat` ranges from 0 to 18446744073709551615.
Converting a negative `Int` to `Nat` returns `Err(DataError)`.
Converting a `Nat` above the maximum `Int` returns `Err(DataError)`.
Conversions do not wrap or truncate.
Numeric `to_string()` produces decimal digits, with a minus sign when needed.
Bool conversions produce `true`/`false` text or the numbers 1/0.

```pear
let score: Int = 107
log(try score.clamp(0, 100))
log(score)
```

This prints `100`, then `107`. The method does not change `score`.

## Strings and bytes

Strings contain valid UTF-8. A string index selects one Unicode scalar value.
It does not select a byte or a grapheme cluster. Indices start at zero.
An invalid index causes a runtime failure.
Bytes can contain any byte value. A byte index returns a `Nat` from 0 to 255.

| Operation | Signature |
| --- | --- |
| `print`, `log` | `(value: T) -> Unit` |
| `len` | `(value: T) -> Nat` for strings, bytes, and containers |
| `String.replace` | `(self: String, search: String, replacement: String) -> String` |
| `string_replace_first` | Same arguments and result as `String.replace` |
| `String.bytes` | `(self: String) -> Bytes` |
| `std.data.bytes` | `(text: String) -> Bytes` |
| `std.data.slice_bytes` | `(bytes: Bytes, begin: Nat, length: Nat) -> Bytes fails std.data.DataError` |
| `std.data.text` | `(bytes: Bytes) -> String fails std.data.DataError` |
| `String.from_codepoint` | `(codepoint: Nat) -> String fails std.data.DataError` |
| `String.from_codepoints` | `(codepoints: List[Nat]) -> String fails std.data.DataError` |
| `String.codepoint_at` | `(self: String, index: Nat) -> Nat fails std.data.DataError` |
| `String.codepoints` | `(self: String) -> List[Nat]` |
| `Bytes.from_list` | `(values: List[Nat]) -> Bytes fails std.data.DataError` |

Both output functions append one newline.
Byte output uses lowercase hexadecimal.
Replacement changes the first literal match only.
An empty search inserts the replacement once at the start.
The receiver does not change.

### Code points

A code point is the number of a Unicode character. These calls need no import:

```pear
let fruit = try String.from_codepoint(0x1F350)
log(fruit)                                          // 🍐
log(try fruit.codepoint_at(0))                      // 127824
log(try String.from_codepoints([72, 105, 127824]))  // Hi🍐
log("Hi🍐".codepoints())                            // [72, 105, 127824]
```

`from_codepoint` and `from_codepoints` accept every Unicode scalar value,
including 0. Surrogates (0xD800 through 0xDFFF) and values above 0x10FFFF
return `DataError`. An index past the end also returns `DataError`.
`codepoint_at` takes constant time for ASCII text. Otherwise it scans from the
start, so call `codepoints()` once to visit every character.
Use `from_codepoints` instead of joining many one-character strings.

`data.slice_bytes` returns an owned byte range that shares the original storage.
Offsets and lengths are in bytes, so a range can split a UTF-8 character.
`data.text` validates the selected range and copies partial ranges into
independent, terminated strings. A small nonempty slice retains the input
allocation until the last slice is released.

`Bytes.from_list` builds binary data. Each value must be 0 through 255:

```pear
import std.data as data
let pear = try Bytes.from_list([240, 159, 141, 144])
log(try data.text(pear))  // 🍐
```

### String methods

| Method | Result | Error |
| --- | --- | --- |
| `length()` | `Nat` | — |
| `is_empty()` | `Bool` | — |
| `contains(search: String)` | `Bool` | — |
| `starts_with(prefix: String)`, `ends_with(suffix: String)` | `Bool` | — |
| `trim()` | `String` | — |
| `split(separator: String)` | `List[String]` | `std.data.DataError` |
| `repeated(count: Nat)` | `String` | `std.data.DataError` |
| `to_ascii_lowercase()`, `to_ascii_uppercase()` | `String` | — |
| `to_int()`, `to_nat()`, `to_bool()` | `Int`, `Nat`, or `Bool` | `std.data.DataError` |

`length()` counts Unicode scalar values, like `len`.
It does not count UTF-8 bytes or visible grapheme clusters.
For example, `"é🫐"` has length 2.
Search, prefix, and suffix checks use literal, case-sensitive text.
An empty search, prefix, or suffix matches.

`trim()` removes ASCII space, tab, line feed, carriage return, vertical tab,
and form feed from both ends.
It preserves internal whitespace and non-ASCII whitespace, including no-break space.
The ASCII case methods change only `A`–`Z` or `a`–`z`.
They preserve all other Unicode characters.
They do not perform Unicode case folding or locale-specific conversion.

`split()` keeps empty fields, including a field after a trailing separator.
For example, `"pear,,plum,"` split on `","` has four fields.
An empty receiver with a nonempty separator gives one empty field.
An empty separator returns `Err(DataError)`.
`repeated(0)` and repeating an empty string return an empty string.
The name is `repeated`, because `repeat` is a language keyword.
A result whose byte length plus its terminator cannot fit the host address
space returns `Err(DataError)`.
A genuine allocation failure is a fatal runtime error.

String conversions accept only these complete forms:

- `to_int()`: an optional `+` or `-`, then one or more ASCII digits.
- `to_nat()`: one or more ASCII digits, without a sign.
- `to_bool()`: exactly `true` or `false`.

Whitespace, separators, fractional values, and numeric overflow return `Err(DataError)`.
Use `trim()` explicitly if input may contain surrounding ASCII whitespace.

## DateTime

The prelude supplies a real Pear `DateTime` class and UTC factory functions.
No import is needed.
Use `datetime(...)`, `datetime_now()`, `datetime_utc(...)`, or
`datetime_from_unix_milliseconds(...)` to create validated values.
Its prototype methods read components, replace dates or times, add signed
amounts, and compare values without changing the receiver.
Failures use `std.temporal.TimeError`.

Read the [DateTime guide](datetime.md) for examples, boundaries, and the
unchecked low-level constructor contract.

## Filesystem

`std.files.Files` is an explicit effect.
Use `import std.files.{Files, FileError}` to import the effect and its error.
The `std.files.read` function calls `Files.read` from its Pear body.
It uses the active provider. Without an override, it uses the native provider.
Each operation below can fail with `std.files.FileError`.

| Operation | Signature |
| --- | --- |
| `read` | `(path: String) -> String` |
| `write` | `(path: String, content: String) -> Unit` |
| `exists` | `(path: String) -> Bool` |
| `list` | `(path: String) -> List[String]` |
| `remove` | `(path: String) -> Unit` |
| `mkdir` | `(path: String) -> Unit` |

Paths use the host platform's filesystem rules.
Paths must not contain a NUL character.
`read` rejects invalid UTF-8.
`write` replaces the file contents.
`list` returns immediate entry names. The order is not specified.
`mkdir` creates one directory. It does not create missing parent directories.
`remove` removes one file or an empty directory.
Missing paths make `exists` return `Ok(false)`.
Other filesystem errors return `Err`.

### Stream a file

`std.stream` reads or writes a large file in parts instead of loading all of it.
Opening a file `uses Files`. Every call can fail with `std.files.FileError`.

```pear
import std.files.{Files, FileError}
import std.stream as stream

export fn count_lines(path: String) -> Int uses Files fails FileError {
  var reader = try stream.reader(path)
  var lines: Int = 0
  while true {
    let line = try stream.read_line(mut reader)
    if line.is_empty() { break }
    lines += 1
  }
  return lines
}
```

| Operation | Signature |
| --- | --- |
| `std.stream.reader` | `(path: String) -> Reader` |
| `std.stream.writer` | `(path: String) -> Writer`. Creates or empties the file. |
| `std.stream.appender` | `(path: String) -> Writer`. Creates the file or adds to its end. |
| `std.stream.read` | `(mut reader: Reader, limit: Nat = 65536) -> Bytes` |
| `std.stream.read_line` | `(mut reader: Reader) -> String` |
| `std.stream.write` | `(mut writer: Writer, data: Bytes) -> Unit` |
| `std.stream.close` | `(mut writer: Writer) -> Unit` |
| `std.stream.stdout_writer` | `(limit: Nat = 65536) -> StdoutWriter` |
| `std.stream.write_all` | `(mut writer: StdoutWriter, data: Bytes) -> Unit` |
| `std.stream.flush` | `(mut writer: StdoutWriter) -> Unit` |
| `std.stream.finish` | `(mut writer: StdoutWriter) -> Unit` |

Reads return an empty value at the end of the file. A line keeps its ending and
must be UTF-8. Each read or line is limited to 16 MiB.
Dropping a stream closes it, but only `close` reports a failed final write.
Close a writer before you rely on its file.
Streams read the real filesystem, so they return `FileError` under Record, Replay
or a custom `Files` provider.

`stdout_writer` buffers at most its limit, from 1 byte through 16 MiB.
`write_all` accepts binary bytes and drains full buffers synchronously.
`flush` writes pending bytes and flushes standard output. `finish` does the same
and marks this writer finished; it does not close standard output.
Each drain is synchronized with `cli.write_stdout`, `cli.write_stderr`,
`print`, and `log`. Do not mix buffered and direct output when their ordering
matters; pending bytes appear only when a drain occurs.
An output error can occur after a prefix was written. It makes the writer
unusable, so later calls cannot accidentally repeat that prefix. A failed
`write_all` does not report the committed byte count. Call `finish` to report
delayed output errors. Dropping an unfinished writer discards its pending bytes.

## Maths

| Operation | Signature | Error |
| --- | --- | --- |
| `std.maths.abs` | `(value: T) -> T`, numeric `T` | Context failure on integer overflow |
| `std.maths.min`, `max` | `(left: T, right: T) -> T`, ordered `T` | Context failure for unordered values |
| `std.maths.sqrt`, `sin`, `cos`, `floor`, `ceil`, `round` | `(value: Float) -> Float` | `std.maths.MathError` |
| `std.maths.pow` | `(base: Float, exponent: Float) -> Float` | `std.maths.MathError` |

Trigonometric arguments use radians.
`round` rounds halfway values away from zero.
Domain and range errors return `Err`.
Integer operators check overflow and division by zero.
`Int` uses signed 64-bit values. `Nat` uses unsigned 64-bit values.
`Float` uses binary64.
Numeric generic inputs must use `Int`, `Nat`, or `Float`.
`abs` returns the base numeric type when its input has a refinement.
Ordered generic inputs must use numbers, strings, or bytes.
The compiler rejects unsupported generic arguments, including through aliases.

## Net

Each operation can fail with `std.net.NetError`.

| Operation | Signature |
| --- | --- |
| `std.net.get` | `(url: String) -> String` |
| `std.net.request` | `(method: String, url: String, body: String) -> String` |
| `std.net.tcp_listen` | `(host: String, port: Nat) -> std.net.Socket` |
| `std.net.tcp_local_port` | `(socket: std.net.Socket) -> Nat` |
| `std.net.tcp_accept` | `(mut listener: std.net.Socket) -> std.net.Socket` |
| `std.net.tcp_connect` | `(host: String, port: Nat) -> std.net.Socket` |
| `std.net.tcp_send` | `(mut socket: std.net.Socket, data: Bytes) -> Nat` |
| `std.net.tcp_receive` | `(mut socket: std.net.Socket, limit: Nat) -> Bytes` |
| `std.net.close` | `(mut socket: std.net.Socket) -> Unit` |

HTTP uses libcurl. HTTPS uses its configured TLS provider.
Certificate checks remain enabled.
Only HTTP and HTTPS URLs are accepted.
The result contains the UTF-8 response body.
HTTP status 400 or greater returns an error.
The connection timeout is 5 seconds. The HTTP timeout is 30 seconds.
Redirects are not followed automatically.

Use `tcp_connect` with a host name or address and a port from 1 to 65535.
Use `tcp_listen` with a numeric IP address. Port `0` selects a free port.
Read the port with `tcp_local_port`. Use `tcp_accept` to get a new connection.
See [Build a TCP service](services.md) for an HTTP example.
`tcp_send` sends the complete input or returns an error.
`tcp_receive` returns at most `limit` bytes.
With a positive limit, an empty result indicates the end of the input.
The receive limit must not exceed `INT_MAX`.
Each blocking accept, send or receive has a 5-second host timeout.
Dropping the last socket owner closes the socket.
An explicit second close returns an error.

## Data

| Operation | Signature | Error |
| --- | --- | --- |
| `std.data.sort` | `(items: List[T]) -> List[T]` | Context failure for unordered elements |
| `std.data.range` | `(begin: Int, end: Int) -> List[Int]` | Context failure on allocation |
| `std.data.list` | `() -> List[T]` | — |
| `std.data.map` | `() -> Map[K,V]` | — |
| `std.data.set` | `() -> Set[T]` | — |
| `std.data.contains` | `(items: T, key: K) -> Bool` | — |
| `std.data.get` | `(items: Map[K,V], key: K) -> V` | `std.data.DataError` |
| `std.data.put` | `(mut items: Map[K,V], key: K, value: V) -> Unit` | — |
| `std.data.append` | `(mut items: List[T], value: T) -> Unit` | — |
| `std.data.remove` | `(mut items: List[T], index: Nat) -> Unit` | Context failure for an index out of range |
| `std.data.keys` | `(items: Map[K,V]) -> List[K]` | — |
| `std.data.values` | `(items: Map[K,V]) -> List[V]` | — |
| `std.data.iterator` | `(items: List[T]) -> std.data.Iterator[T]` | — |
| `std.data.next` | `(mut iterator: std.data.Iterator[T]) -> T` | `std.data.EndOfIteration` |

Lists preserve element order.
Sets remove equal duplicate elements.
Map keys use value equality.
A duplicate map key replaces the previous value.
Keys and values use insertion order.
`contains` checks map keys or list, tuple, and set elements.

`sort` returns a stable, independent list.
It orders numbers, strings, or bytes.
It does not change the input.
`range` excludes `end`. An empty or descending range returns an empty list.
A `for` loop directly over `range` counts without creating the list.
`remove` releases one item. The other items keep their order.
`iterator` owns an independent snapshot of the list.
`next` returns `Err(EndOfIteration)` after the last item.
Linear elements require an explicit move. Copying operations reject them.
`sort` requires ordered, copyable elements.
`get` and `values` require copyable values. `keys` requires copyable keys.
`get` returns an independent copy. If the stored value is itself a Result,
the lookup keeps both layers: a stored `Err(e)` gives `Ok(Err(e))`.
Only a missing key gives a lookup `Err(DataError)`.
`put` requires copyable keys and values.
`iterator` and `next` require copyable elements.

### Packed numbers and snapshots

Use `std.data.packed_ints()` or `packed_nats()` for a growable sequence of
64-bit integers or natural numbers. These are separate linear types, not
implicit conversions from `List`. Use `push_int` / `push_nat` to append and
`set_int` / `set_nat` to replace. Reads return numbers, never borrows.

```pear
import std.data as data
var offsets = data.packed_nats()
data.push_nat(mut offsets, 12)
let before = try offsets.slice(0, offsets.size())
try data.set_nat(mut offsets, 0, 30)
log(try before.get(0))   // 12
log(try offsets.get(0))  // 30
```

`size()` returns a `Nat`. `get(index)`, replacement and `slice(begin, length)`
fail with `DataError` for out-of-bounds access. An empty slice at the end is
valid. Each slice owns its page directory and can outlive the original.
It shares only the pages that cover the slice, not individual element owners.
Writing to either sequence copies a shared page (256 numbers) before changing
it. Use an ordinary list for generic algorithms or nonnumeric elements.

## Environment and secrets

`std.env` reads environment variables. Each value arrives as a `Secret`.

| Operation | Signature | Error |
| --- | --- | --- |
| `std.env.get` | `(name: String) -> std.secret.Secret` | `std.env.EnvError` |
| `std.env.names` | `() -> List[String]` | — |
| `std.secret.create` | `(value: String) -> std.secret.Secret` | — |
| `Secret.use` | `() -> String` | — |

```pear
import std.env as env
import std.secret as secret

let token = try env.get("API_TOKEN")
log(token)                            // [env.API_TOKEN]
log("token: " + token)                // token: [env.API_TOKEN], with warning P602
let header = "Bearer " + token.use()  // the real value

let pin = secret.create("1234")
log(pin)                              // [redacted]
```

A Secret stays redacted when printed, logged, joined to text or nested in
another value. Code that needs a String, such as a file or network call, does not
accept a Secret. Call `.use()` where you need the value, and keep that String
short-lived: Pear no longer protects it. For example, Record saves a used value
in plain text if you pass it to an effect.

`==` compares the contents of two Secrets. The time taken can reveal the length
but not where they differ. Pear clears a Secret's own memory after its last
owner drops it. It cannot clear the process environment or Strings from `.use()`.

`get` fails for a missing variable, a value that is not UTF-8, or a name that is
empty or contains `=` or NUL. An empty value is valid. `names` returns sorted
names without values. It skips names that are not UTF-8. Pear cannot change the
environment. WASI programs see only the variables that the host passes.

## JSON

`std.json` parses and writes JSON. `Value` can hold only valid JSON data.
Every error is `std.json.JsonError`.

```pear
import std.json as json

let order = try json.parse("{\"fruit\": \"pear\", \"counts\": [3, 4]}")
let counts = try order.field("counts")
log(try (try counts.item(0)).as_int())  // 3
log(try json.stringify(order))          // {"fruit":"pear","counts":[3,4]}
```

| Operation | Signature |
| --- | --- |
| `std.json.parse` | `(text: String) -> Value fails JsonError` |
| `std.json.stringify` | `(value: Value) -> String fails JsonError` |
| `Value.kind` | `() -> String`: `null`, `bool`, `int`, `float`, `string`, `list` or `map` |
| `Value.as_bool`, `as_int`, `as_float`, `as_string` | The plain Pear value, or `JsonError` for another kind |
| `Value.as_list`, `as_map` | `List[Value]` or `Map[String, Value]`, or `JsonError` |
| `Value.field` | `(name: String) -> Value fails JsonError` |
| `Value.item` | `(index: Nat) -> Value fails JsonError` |
| `std.json.null` | `() -> Value` |
| `std.json.from_bool`, `from_int`, `from_string`, `from_list`, `from_map` | One Pear value to `Value` |
| `std.json.from_float` | `(value: Float) -> Value`. NaN or infinity gives `JsonError`. |

Parsing is strict. It rejects duplicate keys, trailing text and more than 128
nested levels. A parse error gives a byte position. Maps keep their key order.
Integers from −2⁶³ to 2⁶⁴ − 1 keep every digit. `as_int` fails above 2⁶³ − 1.
`as_float` also accepts integers. Floats keep a fraction, so `2.0` stays `2.0`.

### Indexed JSON documents

`json.document(text)` creates a separate, owned `Document`. `root(document)`
returns a `Cursor`; `field_at(document, cursor, name)` and
`item_at(document, cursor, index)` return checked cursors. A cursor is an
owned identifier, not a borrow: it must be used with the same live document.
`kind_at`, `emit_at`, `number_text_at`, `bool_at`, `int_at`, `float_at`, and
`string_at` return owned results or `JsonError`. Document kinds use `number`
for both integer and floating number tokens.
Field and index lookup scan siblings. For a linear walk of a large array,
start with `item_at(document, array, 0)` and advance with
`next_at(document, item)` until there is no next sibling (`JsonError`).

The document retains validated source text and node spans. `emit_at` preserves
the selected token's original JSON spelling, and `number_text_at` preserves
the complete numeric lexeme even when it cannot fit a Pear number. Numeric
conversions can fail when the existing JSON numeric representation cannot
represent the value. Parsing rejects duplicate decoded keys, invalid UTF-8,
trailing text, and values deeper than 128 levels, but accepts syntactically
valid numbers outside the range of the original `parse` API.

`document_with(text, depth, duplicates)` and `parser_with(depth, duplicates)`
accept a maximum depth from 1 through 128 (root counts as 1, default 128).
The duplicate policy is `"reject"` by default. `"first"` and `"last"`
choose which occurrence `field_at` returns without discarding source text.
Replacement uses the same options.

`select_field(text, name, depth, duplicates)` returns the original JSON text
of one top-level field, not a decoded string. The last two arguments have
the same defaults. It validates the entire input without copying the source
or building a node table. Validation still needs temporary storage for
decoded strings and, under `"reject"`, the keys of open objects.

`select_paths(text, paths, depth, duplicates)` accepts `List[List[String]]`.
It validates one complete input in one scan, including unselected values.
It returns owned JSON tokens in path order. An empty path selects the root.
Each component is a literal decoded object key or, in an array, a zero-based
decimal index (`"0"`, `"1"`, ... without leading zeros). Missing members
and paths through scalars return an empty String, distinct from `"null"` and
the JSON token `""`. Duplicate policy applies at every level. With `"last"`,
a later parent replaces the earlier parent even if it lacks a requested child.
Use this for a small set of paths. The scanner compares active members against
the requested paths and copies all selected tokens, even if you later discard them.

```pear
let parts = try json.select_paths(line, [["id"], ["items", "0", "name"]], 128, "last")
```

`write_at(mut output, document, cursor)` appends the original JSON token to
a `std.builder.Builder`. `write_string_at(mut output, document, cursor)`
appends the decoded contents of a JSON string without quotes. Both return
`Unit` and can fail with `JsonError`. They check the cursor before writing.
The builder owns the appended bytes even after document replacement or drop.

`minify(text, depth, duplicates)` validates the entire input and returns
an owned String without JSON whitespace outside strings. It preserves number
spelling, escapes, key order, and all occurrences of permitted duplicate keys.
It does not normalize values as `parse` followed by `stringify` can.
The depth and duplicate options have the same defaults as `document_with`.

`replace_at(mut document, cursor, text)` validates the replacement and the
resulting document before changing the owner. Every successful replacement
invalidates **all** earlier cursors; obtain a new root. Failure leaves the
document and its cursors unchanged. The document owns its contents until drop;
a cursor alone retains nothing. No function returns a borrow.

For incremental framing, create `parser()`, then call
`feed(mut parser, bytes, eof)` with bytes. The returned `Nat` is the number of
bytes consumed from that call; retain any suffix for another parser.
`parser_status` is `need_more`, `ready`, `eof`, or `error`.
Once ready, `finish(mut parser)` transfers the owned document out. Empty input
at EOF reports `eof`; a truncated or invalid value reports an error. A
top-level number or literal needs a delimiter or EOF before it is complete.
Chunks may split UTF-8 and escapes. Framing visits each supplied byte once,
then validates the completed frame; it retains the entire frame in memory.

`field` and `item` copy the value they return. Fetch a nested part once and
keep it instead of repeating the full path in a loop.

## Builders

Joining strings in a loop copies the text each time. A builder grows one
buffer instead, so the total work follows the size of the result.

```pear
import std.builder as builder

var page = builder.create()
builder.append(mut page, "green ")
builder.append_bytes(mut page, "pear".bytes())
log(try builder.to_text(page))  // green pear
```

| Operation | Signature |
| --- | --- |
| `std.builder.create` | `() -> Builder` |
| `std.builder.append` | `(mut builder: Builder, text: String) -> Unit` |
| `std.builder.append_bytes` | `(mut builder: Builder, data: Bytes) -> Unit` |
| `std.builder.to_text` | `(builder: Builder) -> String fails std.data.DataError` |
| `std.builder.to_bytes` | `(builder: Builder) -> Bytes` |
| `std.builder.drain_bytes` | `(mut builder: Builder) -> Bytes` |

A builder has one owner. `to_text` fails if the bytes are not UTF-8.
Both `to_` calls copy the contents and leave the builder ready for more.
`drain_bytes` transfers its accumulated storage into the returned `Bytes` and
resets the builder. Append can reuse the builder after the drain.

## Temporal

Each operation can fail with `std.temporal.TimeError`.

| Operation | Signature |
| --- | --- |
| `std.temporal.now` | `() -> Int` |
| `std.temporal.monotonic` | `() -> Int` |
| `std.temporal.sleep` | `(milliseconds: Nat) -> Unit` |
| `std.temporal.format` | `(unix_milliseconds: Int) -> String` |
| `std.temporal.parse` | `(timestamp: String) -> Int` |
| `std.temporal.parts` | `(unix_milliseconds: Int) -> List[Int]` |
| `std.temporal.from_parts` | `(year: Int, month: Int, day: Int, hour: Int, minute: Int, second: Int, millisecond: Int) -> Int` |

`now` returns milliseconds since the Unix epoch.
`monotonic` returns milliseconds from the host's monotonic clock.
Its epoch is not specified. Use differences, not absolute values.
Sleep checks task cancellation at intervals of at most 10 milliseconds.
Host scheduling can delay wake-up.

Formatting produces UTC `YYYY-MM-DDTHH:mm:ss.sssZ`.
Parsing accepts that form or UTC without the fractional part.
Years must be from 0000 to 9999.
Invalid calendar dates and leap-second fields return errors.
No local timezone conversion occurs.
`parts` returns year, month, day, hour, minute, second, and millisecond in that order.
`from_parts` validates these components and returns Unix milliseconds.
Both use the same calendar bounds as parsing and formatting.
They handle negative epochs without truncating them into the next day.
The DateTime source uses these operations instead of parsing formatted strings.

## Concurrency

Each operation can fail with `std.concurrency.ConcurrencyError`.

| Operation | Signature |
| --- | --- |
| `std.concurrency.thread` | `(function: fn() -> T) -> Task[T]` |
| `std.concurrency.join` | `(task: Task[T]) -> T` |
| `std.concurrency.lock` | `() -> std.concurrency.Lock` |
| `std.concurrency.acquire` | `(lock: std.concurrency.Lock) -> Unit` |
| `std.concurrency.release` | `(lock: std.concurrency.Lock) -> Unit` |
| `std.concurrency.pool` | `(workers: Nat) -> Pool` |
| `std.concurrency.batch` | `(mut pool: Pool, input: List[Bytes], callback: fn(Bytes, Nat) -> Nat) -> List[Nat]` |
| `std.concurrency.batch_bytes` | `(mut pool: Pool, input: List[Bytes], callback: fn(Bytes, Nat) -> Bytes) -> List[Bytes]` |

`pool` creates a linear handle with 1 to 64 reusable native workers.
Each synchronous batch lends its input until every worker finishes.
It calls the pure, nonfailing callback once per input with its zero-based index.
The output has the same order as the input, even if workers finish out of order.
The bytes callback must return an owned value, not its borrowed input.
Callbacks cannot capture values, access globals, spawn tasks, or create pools.
Nested pools and tasks are rejected instead of waiting for worker capacity.
The limit applies to each pool, not to all pools in a process.
The batch allocates space for its results; it does not bound result size.
Cancellation is cooperative and waits for active callbacks to finish.
WebAssembly reports a concurrency capability error for pool creation.

```pear
import std.concurrency as tasks

fn size(item: Bytes, index: Nat) -> Nat { len(item) }
var workers = try tasks.pool(2)
let input = ["a".bytes(), "pear".bytes()]
log(try tasks.batch(mut workers, input, size))  // [1, 4]
```

Use [`async`](async.md) to start most calls. It needs no import.
Some operations let other `async` tasks run while they wait:

| Operation | While it waits |
| --- | --- |
| `sleep`, `join`, `acquire` | The task gives its worker to another task. |
| `net` requests and socket operations | The task gives its worker to another task. |
| `process.run`, `process.shell` | The task gives its worker to another task. |
| File operations | A helper thread does the blocking work. |

A loop in an `async` call also lets other tasks run at intervals.
A single native operation, such as a large sort, keeps its worker until it ends.
A socket operation keeps its 5-second timeout in an `async` call.

`thread` requires an active `scope`.
Its callback must be pure and must not declare failures.
It starts a real native thread. Outside an `async` call, `spawn` does too.
Task completion can overlap.
A scope joins all children on normal return, failure, and cancellation.
Dropping a task handle does not detach its child.

A child inherits the provider environment.
Read-only scalar and copyable data arguments use independent snapshots.
Read-only linear values remain borrowed until that child joins.
An explicit `await` can end that child's loan before the scope ends.
Mutable arguments remain exclusive loans.
Take arguments transfer their original identity.
The compiler must prove each loan's lifetime and exclude conflicting access.

The first recorded `spawn`, `thread` or scope-body failure requests cancellation.
An `Err` from an `async` task does not. See
[async errors](language.md#handle-an-async-error).
The scope reports that same failure after all children join.
A later canceled child cannot replace its domain error payload.
Runtime faults use a separate context failure channel.
An await or implicit scope join propagates a child runtime fault before user
`try` or `match` code. It does not fabricate `ConcurrencyError`.
A genuine runtime fault stays fatal during cleanup.
Cancellation alone does not hide an earlier domain error.
Cancellation is cooperative.
Runtime calls and compiler loop checks observe cancellation.
Native code, DNS, or a blocked host operation can delay cancellation.
The runtime does not terminate a thread forcibly.

Locks are shared synchronization handles.
They are not recursive.
The task that acquired a lock must release it.
It can continue on a different thread and still own the lock.
Releasing another task's lock returns an error.
The API does not prevent a program from creating a lock-order deadlock.

## Crypto

OpenSSL provides these operations.
Pear does not implement a custom cipher, hash, random generator, or comparison.

| Operation | Signature | Error |
| --- | --- | --- |
| `std.crypto.sha256` | `(data: Bytes) -> Bytes` | `std.crypto.CryptoError` |
| `std.crypto.hmac_sha256` | `(key: Bytes, data: Bytes) -> Bytes` | `std.crypto.CryptoError` |
| `std.crypto.random_bytes` | `(count: Nat) -> Bytes` | `std.crypto.CryptoError` |
| `std.crypto.constant_time_equal` | `(left: Bytes, right: Bytes) -> Bool` | Context capability failure on unsupported platforms |

Hash and HMAC results contain 32 raw bytes.
Random bytes come from OpenSSL's system-seeded random provider.
Random requests and HMAC key lengths must not exceed `INT_MAX`.
Equal-length comparison uses `CRYPTO_memcmp`.
Length differences are public and can return immediately.
This API does not provide password hashing or encryption.

## Record and Replay

Capture actual effect outcomes with:

```sh
pear run application.pr --record recording.json
```

The path gets `.json` if it does not already have that suffix.
Capture executes each effect operation once.
It saves the real arguments and success or error result.
It includes child tasks and global destructor effects.
File-open, serialization, write, flush, and close errors make the run fail.
Capture never reports unsupported opaque values as fabricated data.

Replay accepts this UTF-8 format:

```json
{"version":1,"calls":[
  {"effect":"std.files.Files","operation":"read","arguments":["app.conf"],
   "result":{"Ok":"theme=dark"}},
  {"effect":"std.files.Files","operation":"read","arguments":["absent"],
   "result":{"Err":{"type":"std.files.FileError","message":"not found"}}}
]}
```

New recordings use canonical class names and typed field data.
Short class names such as `FileError` are not accepted.
The legacy message-only error form above remains valid with its canonical name.
The compiler supplies an immutable result schema for each custom effect call.
Replay checks all fields and reconstructs the declared numeric and container types.
It checks canonical nominal error identities before user `try` or `match` code.
It runs refinement checks outside the Replay and recording locks.
Malformed values and ambiguous unions cause a runtime failure.
For example, an integer cannot satisfy a declared `String` result.
An untagged positive integer cannot select between `Int` and `Nat` in a union.

Lists, tuples, and sets use JSON arrays.
Bytes use `{"$bytes":[0,255]}`.
String-key maps use JSON objects.
Other maps use `{"$map":[[key,value]]}`.
A single string key named `$map` also uses the pair form to avoid ambiguity.
Objects use `{"type":"module.Class","fields":{"field":value}}`.
A `std.json` value uses its plain JSON form.
Functions, tasks, OS resources, and secrets cannot be saved or reconstructed.
Live provider results keep their original ownership identity after validation.
Replay ignores unrelated top-level metadata.
It matches the effect, operation, and arguments under a lock.
Map and set argument order does not change their value match.
It consumes the next matching unused entry.
A miss causes a runtime failure. It never performs live I/O for a miss.
An absent provider also fails execution. It does not fabricate an undeclared error value.
Concurrent capture records completion order.
Identical concurrent calls consume saved entries in lock-acquisition order.

## Ownership and platform limits

Frames own explicit values. They do not trace the heap.
The runtime has no tracing garbage collector.
Moves preserve identity.
Implicit copies reject destructor-bearing or linear values, including nested ones.
An explicit `with` creates an independent object.
It can create a new destructor-bearing instance.
Each deliberate instance runs its destructor once.
`with` rejects resource fields that have no independent copy operation.

Internal reference counts protect task handles, shared lock and Replay resources,
and the identity of a task group's first error.
They do not permit arbitrary writable aliases in source programs.
The compiler checks ownership and borrowing.
Runtime code also checks bounds, frozen values, arithmetic, and resource types.

Native builds require POSIX threads and sockets, libcurl, OpenSSL, and libm.
Link with `-lcurl -lcrypto -lm -pthread`.

WebAssembly builds use Clang for the C runtime, wasm-ld, a WASI sysroot, and a
real WASI host.
Pure values, arithmetic, strings, and collections work in that target.
Console and clock operations require host support.
The current wasm runtime returns explicit capability errors for live filesystem, file stream,
network, process, thread, recording capture, terminal input and size,
native windows, and cryptographic operations.
`spawn` also fails. Use `async` for tasks in WebAssembly.
Locks work in every WebAssembly program.
A WebAssembly build that imports `std.ui` stops at compile time with
`std.ui requires a native target`.
Replay can load a saved recording from a directory preopened by the WASI host.
That access does not enable live `Files` operations or recording capture.
It does not substitute fake success.
WebAssembly `async` tasks share one worker. They can wait at the same time,
but they do not calculate at the same time.

## Verification

Run the compiled public-library tests:

```sh
cargo test -p pear-backend --test stdlib
cargo test -p pear-cli --test cli copied_cli_loads_packaged_standard_sources
```

For a change to the beginner methods, use the focused case:

```sh
cargo test -p pear-backend --test stdlib beginner_prototypes
```

It compiles the beginner example and method boundary cases on all three targets.
The saved `beginner-prototypes.json` contains the source, output, and executed
prelude entries.

These tests execute Pear wrappers through ORC, native code, and WASI.
They use local files and loopback sockets.
They check compiled function identities and first-class function values.
The native journey inventories every exported function, prototype method,
and error constructor in the loaded library sources.
It requires each entry to appear in the ORC execution record.
It records bodyless types and effects separately.
This is function-entry evidence. It is not Pear line or branch coverage.
A controlled checked-body edit changes execution with the same artifact cache.
The edit covers a module function and a String prototype method.
WASI tests require explicit errors for unavailable services.

Run the native runtime tests and C coverage check:

```sh
bash .groundwork/scripts/check-runtime.sh
```

The driver uses isolated project-local fixtures.
Network tests bind only to loopback.
It checks allocation failures, identity-preserving moves, real overlap,
first-failure cleanup, capture and Replay, and all library groups.
It runs AddressSanitizer, UndefinedBehaviorSanitizer, and LeakSanitizer.
A separate execution uses ThreadSanitizer.
One named suppression covers the host libp11-kit startup locale allocation.
It does not suppress Pear allocations.

The coverage gate includes every `runtime/*.c` implementation file.
It requires at least 95 percent line coverage for each file.
Branch and function results are also retained.
The Rust metadata gate measures `crates/pear-runtime/src` separately.
Runtime-only tests do not establish that the public Pear wrappers execute.
See [the runtime verification guide](../.groundwork/guides/runtime.md).
