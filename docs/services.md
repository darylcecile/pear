# Build a TCP service

Use [std.net](standard-library.md#net) for sockets. Write the protocol and the
request handlers in Pear. The native runtime supplies the socket operations.
WASI returns `std.net.NetError` with a network capability message.

## Listen and accept

After `import std.net as net`, use these functions. Each can fail with
`net.NetError`.

| Call | Result |
| --- | --- |
| `net.tcp_listen(host: String, port: Nat)` | `net.Socket` |
| `net.tcp_local_port(socket: net.Socket)` | `Nat` |
| `net.tcp_accept(mut listener: net.Socket)` | `net.Socket` |
| `net.tcp_receive(mut socket: net.Socket, limit: Nat)` | `Bytes` |
| `net.tcp_send(mut socket: net.Socket, data: Bytes)` | `Nat` |
| `net.close(mut socket: net.Socket)` | `Unit` |

Specify an IPv4 or IPv6 address. Use `127.0.0.1` for local clients.
Do not use `0.0.0.0` or `::` unless you intend to listen on all interfaces.
Use port `0` to let the host select a free port. Otherwise use `1` to `65535`.
Call `tcp_local_port` on a listener or a connected socket to get its local port.

Each `tcp_accept` returns a separate connected socket. Send and receive on
that socket, not the listener. Accept, send and receive have a 5-second host
timeout per blocking operation. This is not a deadline for a complete request.
A receive can return fewer bytes than you request. With a positive limit,
an empty result means that the peer has finished sending.

Sockets are linear. Borrow a socket to use it. Use `take` to transfer ownership.
When its owner leaves scope, Pear closes the socket, even on an error.
Use `close` to release it sooner. Any further operation on it fails.
Closing a listener does not close the sockets it accepted.

## Run the HTTP example

From the project root, compile [main.pr](../examples/web/main.pr).
Run the native executable so you can read its address before it exits.
The following shell commands send six requests to that address.

```sh
target/debug/pear compile examples/web/main.pr --target native -o target/service
target/service | {
  read -r url || exit 1
  for path in / /health /missing / /health /missing; do
    curl --noproxy '*' --max-time 2 -sS "$url$path"
  done
}
```

The service prints its loopback URL. The shell reads that URL and prints
`Hello, 🍐!`, `ok` and `Not found` twice. The service stops after six
connections. A listen or accept error, including an idle timeout, stops it
with an error. A failed read or send affects only that client.

To start a client program from Pear, use
[`std.process.run`](cli-programs.md#run-a-child-process). Pass the URL as
one argument. Do not put request data in a shell command.

## Define a controller

The [router module](../examples/web/router.pr) defines `controller` and `get`.
The application selects a controller and calls its generated `handle` method
for each connection. It does not need a list of routes or a global registry.

To try a controller without a socket, save this file beside `router.pr`:

```pear
import router as http
import std.net as net

@http.controller("/api")
class StatusController {
  @http.get("/ready")
  fn ready() -> String {
    "ready\n"
  }
}

let app = StatusController()
log(app.dispatch("/api/ready"))
```

Expect `HTTP/1.1 200 OK`, headers and `ready`. Change the path to `/ready`.
Expect `404 Not Found`. Omit the controller argument if you need no prefix.

`@http.get` marks each handler. `@http.controller` adds two methods:

- `dispatch(path)` compares paths in declaration order. The first match
  calls the marked method on this instance. A handler can read `self`.
- `handle(mut peer)` reads the request, calls `dispatch` and sends the reply.
  It returns the byte count or a `net.NetError`. The caller owns the socket.

Keep both import aliases. The generated methods use `http` and `net`.
Run `pear expand examples/web/main.pr` to see the generated calls.
To add a route, add a marked method. It must take no arguments and return `String`.

## Protocol limits

This is a small HTTP/1.1 subset, not a production HTTP server.
It handles one client at a time and one ASCII `GET` per connection.
Use CRLF line endings, one `Host` header and no body, `Content-Length`
or `Transfer-Encoding`. The router compares the request target exactly.
It does not decode URLs, parse query strings or validate a host address.
It reads up to 512 bytes at a time until the blank line. It returns `431`
if the header is incomplete after 4096 bytes or 16 reads. It returns `400`
for malformed or unsupported requests and `404` for unknown routes.
There is no TLS, persistent connection or pipelining support.
