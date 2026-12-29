# Install a Pear main snapshot

Pear publishes development snapshots, not stable releases.
Choose the archive for your computer. Do not use Rosetta for the Mac build.

| System | Archive suffix |
| --- | --- |
| macOS 15 or later on Apple Silicon | `macos-arm64.tar.gz` |
| Ubuntu 24.04 on x86_64 | `linux-x86_64.tar.gz` |

Intel Macs and Windows do not have release archives.

## Homebrew on Apple Silicon

Use this method to build `main` instead of downloading a snapshot.
Install the Xcode Command Line Tools with `xcode-select --install`.
Use native [Homebrew](https://brew.sh/) in `/opt/homebrew`.
Git must have read access to the repository.

```sh
brew tap darylcecile/pear https://github.com/darylcecile/pear.git
brew install --HEAD darylcecile/pear/pear
pear --version
brew test --HEAD darylcecile/pear/pear
```

The [formula](https://github.com/darylcecile/pear/blob/main/Formula/pear.rb)
installs LLVM 20 and OpenSSL 3. It also builds the task scheduler and the `std.ui`
host library, so `pear run` and `pear compile` work with `async` calls and UI programs.
It needs Rust only for the build. To update, run
`brew upgrade --fetch-HEAD darylcecile/pear/pear`.

## Install

Download the `.tar.gz` archive and its `.tar.gz.sha256` file from
[GitHub Releases](https://github.com/darylcecile/pear/releases).
Use the two assets from the same release and platform.
If the repository is private, sign in with an account that has access.

### macOS

Install the Xcode Command Line Tools and native Homebrew as described above.
Then install the dependencies:

```sh
brew install llvm@20 openssl@3
```

In the download directory, use the actual archive name:

```sh
archive=pear-v0.1.0-main.RUN.ATTEMPT.gCOMMIT-macos-arm64.tar.gz
shasum -a 256 -c "$archive.sha256"
```

The workflow checks the ARM64 executable's ad hoc signature. This is not
a Developer ID signature or Apple notarization. If macOS blocks the
download, use the Homebrew source build. Do not turn off Gatekeeper.

### Ubuntu

Install these packages from Ubuntu's repositories.
Enable the standard `universe` repository if it is not already enabled.

```sh
sudo apt-get update
sudo apt-get install --no-install-recommends -y \
  build-essential clang-20 llvm-20-dev libcurl4-openssl-dev libssl-dev
```

For `std.desktop` only, also install `pkg-config` and `libgtk-3-dev`.
`std.ui` does not need them. It needs a display and a graphics driver to show a window.

In the download directory, set `archive` to the downloaded filename:

```sh
archive=pear-v0.1.0-main.RUN.ATTEMPT.gCOMMIT-linux-x86_64.tar.gz
sha256sum --check "$archive.sha256"
```

### Extract the toolkit

Replace `RUN`, `ATTEMPT`, and `COMMIT` with the actual filename values
before you check the archive. Continue only if the checksum is correct.

```sh
mkdir -p "$HOME/.local/opt"
tar -xzf "$archive" -C "$HOME/.local/opt"
toolkit="$HOME/.local/opt/${archive%.tar.gz}"
export PATH="$toolkit/bin:$PATH"
pear --version
pear --help
```

To keep the setting, add the full path to `bin` to your shell configuration.
Checksums detect damaged downloads. They are not publisher signatures.
Pear needs the LLVM 20 shared library even for `--help` and `check`.
`run` and native compilation also need Clang 20, a system linker, C headers,
libcurl and OpenSSL 3. macOS supplies libcurl. The archive needs no Rust or Cargo.

Keep the complete extracted directory.
Do not copy only `bin/pear` to another location.
The executable locates `share/pear/runtime` relative to its own location.
You can move the whole directory or symlink its executable.
Programs importing `std.desktop` also require the desktop runtime sources.
If Homebrew is missing those files, run `brew upgrade --fetch-HEAD darylcecile/pear/pear`.
The bundle contains:

- `bin/pear`: the CLI and LLVM compiler, with embedded public standard modules.
- `bin/pear-lsp`: the matching language server for VS Code.
- `lib/libpear_runtime.a`: the compiled native C runtime.
- `share/pear/runtime/`: runtime C and header files. Pear compiles these for
  each target and caches the result; it does not use a build-machine path.
- `share/pear/runtime/ui/`: the UI host as a static and a shared library.
  Pear links the static library into a compiled program that imports
  [`std.ui`](ui.md). `pear run` loads the shared library.
- `share/pear/runtime/scheduler/`: the task scheduler as a static and a shared
  library. Pear uses it only for a program that contains an `async` call.
  A compiled program includes the static library and does not need the toolkit.
- `share/pear/stdlib/`: readable copies of the embedded standard modules.
- `share/pear/examples/` and `share/pear/docs/`: examples and reference docs.
- `BUILD-INFO.txt`: compiler version, source commit and snapshot tag.

## Install the VS Code extension

Download `pear-language-*.vsix` from the same snapshot as your toolkit archive.
Run `pear lsp install --vsix pear-language-*.vsix` to check `bin/pear-lsp` and
install the extension with VS Code's `code` command. Otherwise, in running VS Code, run **Extensions: Install from VSIX…** in the Command
Palette, select the downloaded file, and reload the window if prompted.
Set **Pear: Server Path** (`pear.serverPath`) to the extracted `bin/pear-lsp`'s
absolute path if it isn't on VS Code's `PATH`, then open a `.pr` file. The same
VSIX works with either toolkit, and neither installation needs a checkout.

To try the [UI tools](ui.md), type `window` in a new `.pr` file.
Select **Pear window**. Hover over `Button` to see its arguments.
Use `view` to add a component or `keyedrow` to add a list row.

## Test the installation

Use a new empty directory outside the Pear source checkout:

```sh
mkdir pear-example
cd pear-example
printf 'log("  PEAR  ".trim().to_ascii_lowercase())\n' > main.pr
pear check main.pr
pear run main.pr
pear compile main.pr --target native -o ./main
./main
```

Both executions print `pear`.
The archive also includes the exact release smoke test.
It checks version, help, source checks, embedded imports and the packaged language
server. It also runs an existing non-desktop program with an older runtime layout.
It checks that JIT and native output match, including a SHA-256 digest.
It runs `async` calls and checks that other programs do not include the scheduler.
Give it a new working directory:

```sh
bash "$toolkit/share/pear/tools/smoke-release.sh" "$toolkit" "$PWD/smoke"
```

This test needs Bash, Python 3 and the native dependencies above.

## Optional WebAssembly support

Neither installation method includes a WASI SDK or a WebAssembly host.
Native installation alone does not establish WASI support.
The compiler also needs an LLVM 20-compatible `wasm-ld`, a WASI sysroot, and
the WASI compiler builtins. On macOS, `brew install lld@20` supplies the
linker. The project tests use wasi-sdk 27 and Wasmtime 52.
Install those separately. Set `PEAR_WASM_LD`, `PEAR_WASI_SYSROOT` and
`PEAR_WASI_BUILTINS` to their actual locations.
Use `pear compile main.pr --target wasm -o main.wasm`, then `wasmtime main.wasm`.
Consult `share/pear/docs/backends.md` and `share/pear/docs/tools.md` in the bundle.
The release smoke job tests native targets only.

## Release identities and workflow

The tag format is `v<VERSION>-main.<RUN_ID>.<ATTEMPT>.g<COMMIT_12>`.
`VERSION` is Cargo's base version.
`pear --version` reports that base version, not the snapshot identity.
Read `BUILD-INFO.txt` to identify the exact snapshot.

The workflow selects one tag for both platforms. A partial retry keeps
that tag. A full rerun selects a new tag.
An existing published release is never overwritten; rerun all jobs to build
and publish a new snapshot.
Tags target the pushed commit, not whatever commit is newest when publishing.
Different main pushes can build in parallel without overwriting each other.
Snapshots do not replace the latest stable release.

The workflow builds the CLI, runtime, and language server on Ubuntu 24.04 and
macOS 15, and packages one platform-independent VSIX.
On each platform, a fresh runner downloads and tests its archive without
checking out the source. Both platforms and the VSIX job must pass before
publication.
Only the publication job receives `contents: write`.
Build and test jobs use read-only repository permissions.
All artifact transfers stay in GitHub Actions and GitHub Releases.

Pull requests to `main` also run the full test suite and benchmarks on macOS.
Pushes to `main`, including merged pull requests, do not repeat them. They build,
package and smoke-test the archives, and only they can publish a release.

For a local packaging check with the build toolchain installed:

```sh
# macOS: export LLVM_SYS_201_PREFIX="$(brew --prefix llvm@20)"
# Ubuntu: export LLVM_SYS_201_PREFIX=/usr/lib/llvm-20
cargo build --locked --release -p pear-cli -p pear-lsp --bins
bash scripts/package-release.sh local-test target/release/pear target/release/pear-lsp dist
```

The local package helper does not publish anything.
