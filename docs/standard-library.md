# Standard library

The compiler uses Rust type metadata in `pear-runtime`.
Compiled native code calls `runtime/pear_runtime.c`.
The runtime does not evaluate source code or an AST.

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
| `std.data.text` | `(bytes: Bytes) -> String fails std.data.DataError` |

Both output functions append one newline.
Byte output uses lowercase hexadecimal.
Replacement changes the first literal match only.
An empty search inserts the replacement once at the start.
The receiver does not change.

## Filesystem

`std.files.Files` is an explicit effect.
Use `import std.files.{Files, FileError}` to import the effect and its error.
The `std.files.read` form is an alias for `Files.read`.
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

TCP uses host sockets and DNS.
Ports must be from 1 to 65535.
`tcp_send` sends the complete input or returns an error.
`tcp_receive` returns at most `limit` bytes.
An empty result indicates the end of the input.
The receive limit must not exceed `INT_MAX`.
Socket send and receive operations use a 5-second host timeout.
Dropping the last socket owner closes the socket.
An explicit second close returns an error.

## Data

| Operation | Signature | Error |
| --- | --- | --- |
| `std.data.sort` | `(items: List[T]) -> List[T]` | Context failure for unordered elements |
| `std.data.range` | `(start: Int, end: Int) -> List[Int]` | Context failure on allocation |
| `std.data.list` | `() -> List[T]` | — |
| `std.data.map` | `() -> Map[K,V]` | — |
| `std.data.set` | `() -> Set[T]` | — |
| `std.data.contains` | `(items: T, key: K) -> Bool` | — |
| `std.data.get` | `(items: Map[K,V], key: K) -> V` | `std.data.DataError` |
| `std.data.put` | `(mut items: Map[K,V], key: K, value: V) -> Unit` | — |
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
`iterator` owns an independent snapshot of the list.
`next` returns `Err(EndOfIteration)` after the last item.
Linear elements require an explicit move. Copying operations reject them.
`sort` requires ordered, copyable elements.
`get` and `values` require copyable values. `keys` requires copyable keys.
`put` requires copyable keys and values.
`iterator` and `next` require copyable elements.

## Temporal

Each operation can fail with `std.temporal.TimeError`.

| Operation | Signature |
| --- | --- |
| `std.temporal.now` | `() -> Int` |
| `std.temporal.monotonic` | `() -> Int` |
| `std.temporal.sleep` | `(milliseconds: Nat) -> Unit` |
| `std.temporal.format` | `(unix_milliseconds: Int) -> String` |
| `std.temporal.parse` | `(timestamp: String) -> Int` |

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

## Concurrency

Each operation can fail with `std.concurrency.ConcurrencyError`.

| Operation | Signature |
| --- | --- |
| `std.concurrency.thread` | `(function: fn() -> T) -> Task[T]` |
| `std.concurrency.join` | `(task: Task[T]) -> T` |
| `std.concurrency.lock` | `() -> std.concurrency.Lock` |
| `std.concurrency.acquire` | `(lock: std.concurrency.Lock) -> Unit` |
| `std.concurrency.release` | `(lock: std.concurrency.Lock) -> Unit` |

`thread` requires an active `scope`.
Its callback must be pure and must not declare failures.
It starts a real native thread. `spawn` uses the same task implementation.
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

The first recorded task or scope-body failure requests cancellation.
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
The thread that acquired a lock must release it.
Releasing another thread's lock returns an error.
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
Functions, tasks, and OS resources cannot be saved or reconstructed.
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

WebAssembly builds use Clang, wasm-ld, a WASI sysroot, and a real WASI host.
Pure values, arithmetic, strings, and collections work in that target.
Console and clock operations require host support.
The current wasm runtime returns explicit capability errors for live filesystem,
network, thread, lock, recording capture, and cryptographic operations.
Replay can load a saved recording from a directory preopened by the WASI host.
That access does not enable live `Files` operations or recording capture.
It does not substitute fake success or sequential tasks.

## Verification

Run the native tests and C coverage check:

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
See [the runtime verification guide](../.groundwork/guides/runtime.md).
