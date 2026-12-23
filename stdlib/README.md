# Pear standard modules

The standard modules use native runtime operations.
Their authoritative types are in `pear_runtime::signatures()`.
Their explicit effects are in `pear_runtime::effects()`.
The compiler resolves these modules without loading source stubs.

| Module | Implementation |
| --- | --- |
| `std.files` | POSIX and C filesystem operations; explicit Files effect |
| `std.maths` | Checked integers and system libm |
| `std.net` | libcurl HTTP/HTTPS and POSIX TCP sockets |
| `std.data` | Owned collections and iterators |
| `std.temporal` | Host clocks and UTC conversion |
| `std.concurrency` | POSIX threads and shared locks |
| `std.crypto` | OpenSSL |

See [the API reference](../docs/standard-library.md).
`smoke.pr` exercises pure operations through compiled Pear code.
The C test driver tests OS operations with local fixtures.
It does not require an external server.
