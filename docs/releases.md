# Install a Pear main snapshot

Each successful push to `main` builds a **GitHub prerelease**.
These are development snapshots, not stable releases.
The first supported platform is **Ubuntu 24.04 on x86_64**.
Other Linux distributions, macOS, Windows and ARM are not release targets yet.

## Install

Download the `.tar.gz` archive and its `.tar.gz.sha256` file from
[GitHub Releases](https://github.com/darylcecile/pear/releases).
Use the two assets from the same release.

Install these packages from Ubuntu's repositories.
Enable the standard `universe` repository if it is not already enabled.

```sh
sudo apt-get update
sudo apt-get install --no-install-recommends -y \
  build-essential clang-20 llvm-20-dev libcurl4-openssl-dev libssl-dev
```

Pear needs the LLVM 20 shared library even for `--help` and `check`.
`run` and native compilation also need Clang 20, a system linker, C headers,
libcurl and OpenSSL 3 development files.
The package manager installs the libraries that these packages require.
Rust and Cargo are not required to use the download.

In the download directory, set `archive` to the downloaded filename:

```sh
archive=pear-v0.1.0-main.RUN.ATTEMPT.gCOMMIT-linux-x86_64.tar.gz
sha256sum --check "$archive.sha256"
mkdir -p "$HOME/.local/opt"
tar -xzf "$archive" -C "$HOME/.local/opt"
toolkit="$HOME/.local/opt/${archive%.tar.gz}"
export PATH="$toolkit/bin:$PATH"
pear --version
pear --help
```

Replace `RUN`, `ATTEMPT`, and `COMMIT` with the actual filename values.
Add the `PATH` setting to your shell configuration to keep it.
Checksums detect damaged downloads. They are not publisher signatures.

Keep the complete extracted directory.
Do not copy only `bin/pear` to another location.
The executable locates `share/pear/runtime` relative to its own location.
You can move the whole directory or symlink its executable.
The bundle contains:

- `bin/pear`: the CLI and LLVM compiler, with embedded public standard modules.
- `lib/libpear_runtime.a`: the compiled native C runtime.
- `share/pear/runtime/`: runtime C and header files. Pear compiles these for
  each target and caches the result; it does not use a build-machine path.
- `share/pear/stdlib/`: readable copies of the embedded standard modules.
- `share/pear/examples/` and `share/pear/docs/`: examples and reference docs.
- `BUILD-INFO.txt`: compiler version, source commit and snapshot tag.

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
It checks version, help, source checks, embedded imports, JIT output and a
compiled native executable. Give it a new working directory:

```sh
bash "$toolkit/share/pear/tools/smoke-release.sh" "$toolkit" "$PWD/smoke"
```

This test needs Bash, Python 3 and the native dependencies above.

## Optional WebAssembly support

The archive does **not** bundle a WASI SDK or a WebAssembly host.
Native installation alone does not establish WASI support.
The compiler also needs an LLVM 20-compatible `wasm-ld`, a WASI sysroot, and
the WASI compiler builtins. The project tests use wasi-sdk 27 and Wasmtime 52.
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

Every build run and build attempt uses a distinct tag and distinct assets.
Retrying only a failed test or publish job uses the original build's candidate.
An existing published release is never overwritten; rerun all jobs to build
and publish a new snapshot.
Tags target the pushed commit, not whatever commit is newest when publishing.
Different main pushes can build in parallel without overwriting each other.
Snapshots do not replace the latest stable release.

The workflow builds the release CLI and native runtime on Ubuntu 24.04.
A second job downloads and tests the archive without checking out the source.
Publication runs only after that test passes.
Only the publication job receives `contents: write`.
Build and test jobs use read-only repository permissions.
All artifact transfers stay in GitHub Actions and GitHub Releases.

The workflow runs after a push to `main`, including a merged pull request.
A feature-branch push or pull request does not publish a release.
This feature-branch change does not publish a release before it reaches `main`.

For a local packaging check with the build toolchain installed:

```sh
export LLVM_SYS_201_PREFIX=/usr/lib/llvm-20
cargo build --locked --release -p pear-cli --bin pear
bash scripts/package-release.sh local-test target/release/pear dist
```

The local package helper does not publish anything.
