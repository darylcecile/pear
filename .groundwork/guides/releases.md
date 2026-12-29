# Native snapshot release

## Scope and dependencies

The archives target Ubuntu 24.04 x86_64 and macOS 15 on Apple Silicon.
Both use LLVM 20, Clang 20, a native linker, libcurl and OpenSSL 3. See
[installation and release semantics](../../docs/releases.md).
The CLI embeds public Pear modules and resolves native runtime sources from
`../share/pear/runtime` beside its executable, with a source-tree fallback
for Cargo development. Only programs that use `std.desktop` require the desktop
runtime sources.

The toolkit keeps the native scheduler in `share/pear/runtime/scheduler/`.
`pear run` loads the shared library. `pear compile` links the static library.
Both do this only for a program that uses `async`.

Main snapshots use unique run/attempt/commit tags because the Cargo version
does not change with every main commit. They are prereleases, not stable
versioned releases. The workflow separates read-only building and smoke testing
from the write-enabled publish job. This avoids publishing an untested archive
or overwriting another push's release.

## Journey

Run `bash .groundwork/scripts/check-release.sh` from the repository root with
the documented build dependencies. It builds the release-profile CLI, compiles
the native runtime archive, packages the runtime sources, stdlib, examples and
docs, verifies the checksum and extracts the result into a new directory.
It then moves the toolkit to a path that contains a space.
The packaged smoke driver checks version/help, embedded standard imports,
JIT output, a compiled native executable, and the packaged language server's
stdio protocol. It also runs an existing non-desktop program against the older
runtime layout without desktop sources.

The driver checks the task scheduler in the same toolkit:

- An `async` program awaits a plain result and a result that follows a short
  sleep. ORC and the native executable must both print `42` and `done`. This
  shows that the installed scheduler works. It does not show that tasks overlap.
  The one-worker progress check in the async measurements covers overlap.
- A program that uses `std.ui` and `async` links two Rust static libraries. ORC
  and the native executable must both print `true` and `42`.
- The older layout has no `scheduler` directory. A program without `async` must
  run and compile there. An `async` program must fail and name `libpear_scheduler`.
- The native `async` executable must contain `pear_scheduler_` symbols and no
  dynamic dependency on `libpear_scheduler`. The Fibonacci executable must
  contain no such symbols. `linkage.txt` records both sizes and dependencies.

On macOS check both executables'
ARM64 slices and code signatures before and after packaging.
Rebuild the native program at the same path and check its new output.

Saved evidence includes build/package logs, checksums, archive contents, the version and help text,
check/run/compile JSON reports, async output, linkage, and exact native output.
The first seven lines
are `55`, `ripe pear`, `pear`, `true`, `42`, `pear $HOME` and `0`.
Check the Unicode capture and that direct arguments are not expanded.
The final line must match the SHA-256 digest of `abc` from Python's `hashlib`.
This exercises OpenSSL in both the installed JIT and the native executable.
These observations establish the local native archive journey, not GitHub
Actions execution or release publication.

Each smoke job runs on a new host of the same platform without a source
checkout. This prevents a build-agent runtime path from hiding an incomplete
archive. Both smoke jobs and the platform-independent VSIX packaging job must
pass before the main-only publish job starts.
The macOS sanitizer, WASI, benchmark and workspace tests run only on PRs.
Pushes to `main` skip them, so a direct push publishes without those tests.
PRs have read-only permissions. A local check does not prove Actions success.

On Apple Silicon, install `llvm@20`, `openssl@3`, `lld@20` and `coreutils`.
Run `bash .groundwork/scripts/setup-wasm-tools.sh` and set the two paths it
prints. Run `bash .groundwork/scripts/check-macos.sh` and then
`RUST_TEST_THREADS=1 cargo test --locked --workspace`. Check the native
sanitizer results, WASI capability errors, NEON and scalar benchmark results,
and both LLVM execution modes. Cross-compilation does not establish runtime
parity. Use `brew test --HEAD darylcecile/pear/pear` to check a Homebrew installation.

## Homebrew formula job

`.github/workflows/homebrew.yml` installs `Formula/pear.rb` from source on
`macos-15`. Homebrew does not load a formula from a path. Thus the job copies
the formula into a temporary local tap and trusts it. The job runs
`brew audit --strict` on the unchanged copy. Then it points `head` in the copy
at the checked-out commit and runs `brew install --HEAD`. It checks that the
installed version contains that commit. Then it runs `brew test`. On a PR, the
commit is the merge commit.

The source build is slow. The job runs on PRs to `main` and pushes to `main`
only when the formula, Cargo files, `crates/`, `runtime/`, `stdlib/` or the
workflow change. A change in only `docs/` or `examples/` does not start it,
because the formula only copies those directories. If the formula starts to
use a new source path, add that path to the workflow filter. You can also start
the job manually. Do not make this job a required check, because GitHub leaves
a required check pending when a path filter skips it.
