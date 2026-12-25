# Pear editor support

## Journey

Install the `pear-lsp` executable with
`cargo install --path crates/pear-lsp --locked`.
Package the VS Code extension from `editors/vscode` with `npm install` and
`npm run package`, then install the generated VSIX. The extension requires
`pear-lsp` on `PATH`; `pear.serverPath` selects a non-default executable.

Opening or changing a `.pr` file sends its full text to the server. Syntax and
semantic diagnostics are published from the Pear parser and checker. The server
also provides completion, hover, signature help, definition, references,
rename, document and workspace symbols, formatting, semantic tokens, and
compiler-suggestion quick fixes. The extension grammar provides TextMate
highlighting before the server starts.
Open `examples/ui/desktop.pr`. Type `desk.` and check for `button`, not
the private `add` operation. Check `term.read_key` in the terminal example.
In `counter.pr`, check that `change` has the signature `fn(Nat) -> Nat`.

## Checks

Run `cargo test -p pear-lsp` for protocol behavior and source-feature tests.
Run `cargo fmt -p pear-lsp -- --check` for server style.
Run `cd editors/vscode && npm ci && npm audit && node --check client/extension.js
&& npm run package -- --out /tmp/pear-language.vsix` for the extension package.

The editor client requires the installed Rust server; packaging the VSIX does
not bundle a platform-specific server executable.
