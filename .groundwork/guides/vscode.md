# Pear editor support

## Journey

Run `pear lsp install` to link `pear-lsp` next to `pear` and verify its
handshake; it installs a `pear-language-*.vsix` through `code` when one is
given with `--vsix` or found beside the toolkit. `pear lsp` also runs the
server directly, and `cargo install --path crates/pear-lsp --locked` still
works. Package the VS Code extension from `editors/vscode` with `npm install`
and `npm run package`. The extension uses `pear.serverPath` when set, then
`pear-lsp` on `PATH` or in common install directories, then `pear lsp`.

Opening or changing a `.pr` file sends its full text to the server. Syntax and
semantic diagnostics are published from the Pear parser and checker. The server
keeps the checker's expression types and resolved symbols. Completion after a
dot re-checks the edited text with a probe member and lists only members of the
receiver's type or namespace. Hover, signature help, definition, type
definition, references, rename, highlights, inlay hints and semantic tokens use
the same resolved symbols; bundled standard sources open from a temporary copy.
It also provides document and workspace symbols, folding and selection ranges,
formatting and compiler-suggestion quick fixes.
In a scratch file, type `fib(10).` after `fn fib(n: Nat) -> Nat` and check
that only `Nat` methods such as `to_string` appear. Hover `Bool.to_string` and
check `fn Bool.to_string() -> String`. The extension grammar provides TextMate
highlighting before the server starts.
Open `examples/async/read_two.pr`. Check that `async` has keyword color. Hover
it and check for "starts a task". Type `asy` and check that completion offers
`async`. A function named `async` must keep function color.
Open `examples/ui/desktop.pr`. Type `desk.` and check for `button`, not
the private `add` operation. Check `term.read_key` in the terminal example.
In `counter.pr`, check that `change` has the signature `fn(Nat) -> Nat`.

Open `examples/ui/todos.pr`. Check that `ui.` lists `Button` and `theme`.
In the keyed row, `todo.` must list `done`, `id` and `name`.
Rename `draft` and check the input and its action. Hover over `Button`.
The signature must start with `view Button(label: String` and show no internal
arguments. In a new file, use the `window` snippet to try a counter.
See the [UI source and lowering decision](../decisions/declarative-ui.md).

## Checks

Run `cargo test -p pear-lsp` for protocol behavior and source-feature tests.
Run `cargo fmt -p pear-lsp -- --check` for server style.
Run `cd editors/vscode && npm ci && npm audit && node --check client/extension.js
&& npm run package -- --out /tmp/pear-language.vsix` for the extension package.

Run `cargo build --locked -p pear-lsp && cd editors/vscode && npm ci &&
npm run test:live` for the live editor test. The test starts a real VS Code
with this extension and the debug `pear-lsp` of this checkout. It opens
`editors/vscode/test/fixture`. The fixture must have no diagnostics. The test
then checks widget completion, widget hover and state rename in a `view`. It
calls the VS Code commands that the editor uses. It does not move the mouse or
press keys.

`test/run.js` sets the VS Code version. The first run downloads that version
into `editors/vscode/.vscode-test/`. The test needs Node 24.5 or later. Set
`PEAR_LSP` to test a different server.
On Linux without a display, use `xvfb-run -a npm run test:live`. VS Code keeps
its data in `~/.cache/pear-vscode-test/` because macOS limits socket paths. A
failed run keeps the logs there. The `editor` CI job runs the test with the
`pear-lsp` from the Linux toolkit.

The editor client requires the installed Rust server; packaging the VSIX does
not bundle a platform-specific server executable.
