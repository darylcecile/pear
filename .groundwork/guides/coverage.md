# Rust workspace coverage

## Journey

Run `groundwork verify workspace-coverage --fresh` from the repository root.
The required check builds every workspace target with all features, runs every
workspace test target, and runs documentation tests. It measures product Rust
source for the language, compiler, and tools.

The requirement is **at least 95% line coverage and 95% region coverage**.
Both the combined workspace and each product crate must meet both requirements.
The driver compares integer counts, not rounded percentages.
It fails on missing prerequisites, failed builds or tests, absent product or test
binaries, missing profiles, absent region data, and zero measurable totals.
It never substitutes line coverage for region coverage.

## Prerequisites

- Rust and Cargo.
- Node.js 18 or newer, Bash, `ar`, and GNU `timeout`. On macOS, install
  Homebrew coreutils.
- `llvm-cov` and `llvm-profdata` from the active Rust toolchain's
  `llvm-tools-preview` component, or matching tools provided by the environment.
- The workspace's normal native build dependencies.

The driver first checks `LLVM_COV` and `LLVM_PROFDATA`, then the active rustc
sysroot's `lib/rustlib/<host>/bin`, then `PATH`. Both tools must match the LLVM
major version reported by `rustc --version --verbose`. Prefer the exact tools
distributed with the Rust toolchain.

```sh
export LLVM_COV=/path/to/matching/llvm-cov
export LLVM_PROFDATA=/path/to/matching/llvm-profdata
# If LLVM is not installed in a standard prefix:
export LLVM_SYS_201_PREFIX=/path/to/backend/llvm-20
groundwork verify workspace-coverage --fresh
```

The compiler backend's LLVM 20 is independent of rustc's coverage LLVM version.
Do not point the coverage variables at backend LLVM tools unless the versions
match rustc.

For a direct check without Groundwork, run:

```sh
bash .groundwork/scripts/check-coverage.sh
```

No command installs tools or hooks. The default total timeout is 900 seconds.
Set `PEAR_COVERAGE_TIMEOUT_SECONDS` to an integer from 1 through 86400 to change
the bound. The timeout includes compilation, tests, and report generation.
The timeout terminates the driver and its child processes.

## Measurement boundaries

The source inventory comes from `cargo metadata` workspace membership.
It includes every product crate's authored Rust source, including custom build
scripts and explicitly configured product targets outside `src/` or outside the
package directory. Cargo example targets also count as product code: they can
ship tools, such as `pear-bench` at `benchmarks/harness.rs`. External target
sources are attributed to the declaring package.
Standalone test and benchmark directories do not enter the product denominator
unless they also contain an explicit product target. Their tests still run.
Inline test code shares its product source file and therefore appears in LLVM's
source-based totals.

There are no product-file exclusion patterns or adjustable pass thresholds.
External dependency, standard-library, and generated output paths do not belong
to the authored product source inventory.

The driver supplies instrumentation, zero optimization, one code generation
unit, debug information, and `link-dead-code` through Cargo's encoded flags.
It includes all workspace test executables, normal product and example
executables, shared libraries, and instrumented object members from product archives. Archive
objects retain code that no test or executable links. Dead-code linking retains
uncalled function mappings. `%p-%m.profraw` profiles also capture product CLIs
spawned by tests. Tests inherit the profile environment.

Rust/LLVM does not assign executable coverage to declarations alone. Code
disabled by platform `cfg`, and generic code for which rustc emits no instance,
also has no measurable machine-code regions. `source-inventory.json` records
every candidate source file; `coverage-summary.json` lists each crate's mapped
and unmapped files so these limits remain visible. All features are enabled,
but coverage remains a measurement for the current host configuration, not a
claim about every target platform. Inspect unmapped files before accepting the
measurement. Native C runtime coverage needs its own check; Rust coverage does
not measure emitted Pear, C, or LLVM programs.

## Isolation and evidence

Each invocation uses a fresh UUID directory under
`.groundwork/tmp/coverage-work/` for its Cargo target/build directories, profiles,
archive objects, and compiler scratch files. It does not clean or reuse the
normal Cargo target directory. Normal Cargo tests can run concurrently.
The driver removes its work directory on normal success or failure. An externally
terminated invocation may leave its UUID directory for manual inspection.

Reports go to `GROUNDWORK_EVIDENCE_DIR` when Groundwork supplies it.
`VERIFY_ARTIFACTS` is also supported. Direct runs without either variable use a
fresh directory under `.groundwork/tmp/coverage-evidence/`.
Reports remain available on a threshold failure:

- `summary.txt` and `coverage-summary.json`: exact workspace and per-crate totals.
- `coverage.json`: full LLVM export, including uncovered regions.
- `report.txt` and `annotated.txt`: readable file totals and annotated source.
- `coverage.profdata`: merged profile counters.
- `metadata.json`, `source-inventory.json`, and `objects.json`: measurement scope.
- `file-mappings.json`: LLVM file summaries before product-source selection.
  Canonical source identity selects exact original LLVM filename spellings.
  The driver checks that every selected mapping survives the final export, so
  external targets with `../` paths cannot silently disappear.
- `cargo-build.jsonl`, `cargo-test.jsonl`, and `cargo-doctest.log`: Cargo evidence.
- `tooling.txt`, `instrumentation.txt`, `commands.json`, and
  `commands.stderr.log`: reproducible tool and command information.

On an earlier failure, inspect `failure.txt` and the command logs. A failed
prerequisite or test does not produce a passing coverage report.
Run `node --test .groundwork/scripts/coverage-report.test.mjs` for focused
threshold and object-selection checks.
Set `PEAR_COVERAGE_INTEGRATION=1` for the same command to also compile a tiny
isolated Rust workspace. This exercise verifies uncalled module measurement,
coverage from a spawned CLI and an external Cargo example tool, a fully covered
pass, and propagation of a real test failure. It needs the same LLVM coverage
tools, but no third-party crates.

## Native C coverage

Run `bash .groundwork/scripts/check-runtime.sh` from the repository root.
This check measures the top-level runtime C files and `runtime/ui/bindings.c`.
The total and each measured file must reach 95 percent line coverage.
On Linux, use GCC and GNU gcov. On macOS, use Homebrew LLVM 23 or newer
and `openssl@3`. LLVM's gcov mode writes an intermediate text report.
Both platforms use the same coverage gate and report format.
On macOS, install Homebrew coreutils for GNU `timeout`.
See the [runtime check guide](runtime.md#checks) for the other prerequisites.
