# Pear Language for Visual Studio Code

This extension adds Pear (`.pr`) syntax highlighting and editor language features. The separate `pear-lsp` server provides parser and type-checking diagnostics, type-aware completion, hover with documentation, signature help, go-to-definition and type definition (including standard-library sources), checker-resolved references and rename, document highlights, document and workspace symbols, inlay hints for inferred types, inferred `uses` and `fails` clauses, and parameter names, folding and selection ranges, formatting, semantic tokens, and quick fixes for compiler suggestions.

Completion after a dot uses the checked type of the receiver: `fib(10).` lists `Nat` methods such as `to_string`, a class value lists its fields and methods, and `Bool.` lists the `Bool` prototype. Import `std.desktop as desk`, then type `desk.` to list the public controls and layouts. Use `import std.terminal as term` and type `term.` for terminal operations. Hover and signature help show callback types such as `fn(Nat) -> Nat`, ownership modes, effects and failures. Install the matching server when you update the extension.

## Build a window

In a new `.pr` file, type `window` and select **Pear window**. The snippet adds a counter:

```pear
import std.ui as ui

view Counter() {
  var count = 0
  Column(gap: 12) {
    Text("Count: " + count.to_string())
    Button("Add", on_click: fn() { count += 1 })
  }
}

try ui.run("Counter", view { Counter() })
```

Type `ui.` to see the module members. Inside `Column`, type `Bu` to find `Button`.
Hover over `Button` to see its arguments. Rename `count` to update the text and the action.

Use the `view` snippet for a greeting. Use `keyedrow` in a view with a mutable list of items.
Each item needs a unique key. See [Build a user interface](https://github.com/darylcecile/pear/blob/main/docs/ui.md).

## Install

With the Pear toolkit on your `PATH`, run:

```sh
pear lsp install
```

This places `pear-lsp` next to `pear`, checks that it answers the language-server handshake, and installs the extension through VS Code's `code` command when a `pear-language-*.vsix` is beside the toolkit or in the current directory (or pass `--vsix FILE`). Use `--dir DIR` to choose another location and `--no-editor` to skip the extension. Reload VS Code afterwards.

The extension finds the server without configuration: it uses `pear.serverPath` when set, then `pear-lsp` on `PATH` or in `~/.cargo/bin`, `~/.local/bin` or `~/.pear/bin`, then `pear lsp`. Run **Pear: Restart Language Server** after changing the server.

### Install manually

Download `pear-language-*.vsix` and the matching toolkit archive for your
platform from the same [GitHub snapshot release](https://github.com/darylcecile/pear/releases).
Follow the [snapshot installation guide](https://github.com/darylcecile/pear/blob/main/docs/releases.md)
to verify and extract the toolkit.

In your running VS Code, run **Extensions: Install from VSIX…** from the Command
Palette and select the downloaded file. Reload the window if prompted.
Set **Pear: Server Path** (`pear.serverPath`) to the absolute path of the
extracted `bin/pear-lsp` if it is not already on VS Code's `PATH`. Open a `.pr`
file to activate Pear support. With Remote SSH, WSL, or a dev container, install
the extension and place the server in the remote environment where it runs.

### Install from source

1. Install Rust and Cargo using the [Pear getting started guide](https://github.com/darylcecile/pear/blob/main/docs/getting-started.md).
2. From the repository root, install the language server:

   ```sh
   cargo install --path crates/pear-lsp --locked
   ```

3. Package and install the extension:

   ```sh
   cd editors/vscode
   npm install
   npm run package
   code --install-extension pear-language-0.1.0.vsix
   ```

Reload the VS Code window if prompted. `pear lsp install` also installs a source-built `pear` as the server.

## Develop the extension

Run `npm install` once, then launch the Extension Development Host from this directory with:

```sh
code --extensionDevelopmentPath="$PWD"
```

In the development host, open a Pear workspace. For language server changes, build or reinstall `pear-lsp` and reload the development host.
