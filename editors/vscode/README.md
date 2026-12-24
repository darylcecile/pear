# Pear Language for Visual Studio Code

This extension adds Pear (`.pr`) syntax highlighting and editor language features. The included language server provides parser and type-checking diagnostics, completion, hover, signature help, go-to-definition, references, rename, document and workspace symbols, formatting, semantic tokens, and quick fixes for compiler suggestions.

## Install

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

Restart VS Code or reload the window. Open a `.pr` file to activate Pear support. The `pear-lsp` executable must be on `PATH`. If it is installed elsewhere, set **Pear: Server Path** (`pear.serverPath`) to its absolute path in VS Code settings.

## Develop the extension

Run `npm install` once, then launch the Extension Development Host from this directory with:

```sh
code --extensionDevelopmentPath="$PWD"
```

In the development host, open a Pear workspace. For language server changes, build or reinstall `pear-lsp` and reload the development host.
