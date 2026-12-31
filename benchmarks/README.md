# Benchmark measurements

## JSON scans

Run `node benchmarks/json_scan.mjs /path/to/baseline/pear target/debug/pear`
from the project root. Use a baseline installation with its own runtime.
Both compilers produce native `-O 3` programs. The driver checks every output
byte on 10,000 JSON lines and reverses run order between trials. It records
ten process times after warmup in `.groundwork/tmp/json-scan/results.json`.
Compare cursor reads with direct writes and path selection at each match rate.
The compaction comparison uses numbers and escapes that both APIs emit alike.

## Compiler measurements

Build the CLI first:

```sh
cargo build -p pear-cli --bin pear
cargo run -p pear-cli --example pear-bench -- --samples 5
```

The harness writes JSON and source files to `.groundwork/tmp/benchmarks`.
Use `--output DIR` to change this path.
Set `PEAR_BIN` if the CLI is not at `target/debug/pear`.

Each sample checks the actual result.
The generated program must print `550000`.
The model must prove the original rule.
An unchanged check must load a saved proof.
The one-line edit must reuse a caller type check and repeat the proof.
The edited proof must find a violation.
The harness fails if any assertion fails.

The report keeps all samples and gives each median in milliseconds:

| Measurement | Boundary |
| --- | --- |
| Process startup | Start a fresh `pear --version` process. Wait for exit. |
| ORC startup | Backend setup before the generated entry call. |
| Generated execution | Actual generated entry call, including lazy compilation. |
| Clean check | Check in process with an empty result cache. |
| Unchanged check | Check identical source with the saved cache. |
| One-line edit check | Check after `s >= 80` changes to `s >= 79`. |
| Native hello, cold / unchanged / edit | Fresh CLI process through native link for `print("Hello")`, then `print("Hallo")`. |
| Native functions, cold / unchanged / edit | Fresh CLI process through native link for 32 functions and a caller, then one leaf-body edit. |

Process startup is not program execution time.
The execution sample includes first-call compilation.
It is not a steady-state machine-code measurement.
Building the Rust compiler is not part of these measurements.
The harness does not claim native or Wasm execution timings. Native executables
are run only to check correctness, outside the compilation timer.
The acceptance test checks Wasm output separately.

## JSON cursor lookup

```sh
pear compile benchmarks/json_lookup.pr -O 2 -o target/json-lookup
time target/json-lookup
```

The program parses one document, then repeats a field lookup, an array
lookup and checked integer conversion 100,000 times. Each run must print
`300000`. Keep compilation outside the timer. For comparisons, warm up each
executable, interleave at least 30 runs per build, and retain the raw times.
Report median CPU and elapsed time separately. Compare the same input through
`examples/price_pipeline.pr` to include parsing, worker scheduling and I/O.
Neither workload measures end-to-end `pear-jq` throughput.

Use `benchmarks/data_operations.pr` with the same procedure for a mixed
workload. It reads an escaped or quoted JSON token in raw and decoded form,
looks up the decoded key in a map, reads an integer, and appends text and
bytes to a builder. After 50,000 iterations it must print `1050000` and
`350000` on separate lines (total price and output byte count).

## Native compilation

For representative compiler performance, use a release-built CLI and harness:

```sh
cargo build --release -p pear-cli --bin pear --example pear-bench
PEAR_BIN=target/release/pear target/release/examples/pear-bench \
  --samples 5 --output target/compile-bench
```

The six `native-{hello,functions}-{cold,unchanged,edit}` metrics include process
startup, parsing, checks, proof-cache access, tool discovery, lowering, artifact
lookups, Clang compilation on misses, and linking at `-O 0`. Each workload and
sample starts with a separate empty Pear cache. Its unchanged and edited builds
reuse that cache and source path, but start new CLI processes. OS filesystem
caches are not flushed. The 32-function workload sums `0` through `31`; the edit
changes the final leaf to `32`, so output must change from `496` to `497`.

`measurements.json` retains every duration, executable byte size, actual checked
output, cache/output paths and both source revisions. `benchmark-result.json`
contains medians. Use `PEAR_BIN` to compare a retained baseline compiler against
the changed compiler with the same harness and different output directories.
Keep toolchain, host, optimization and compiler build profile fixed. Do not run
the two measurements concurrently or use a fixed speed ratio as a test gate.

One five-sample Linux x86_64 comparison using release Pear, Clang/LLVM 20.1.2
and `-O 0` measured the tool-digest cache change as follows:

| Workload | Cold, before / after | Unchanged, before / after | Body edit, before / after |
| --- | --- | --- | --- |
| Hello | 3626 / 3608 ms | 374 / 194 ms | 492 / 306 ms |
| 32 functions | 4680 / 4509 ms | 396 / 212 ms | 546 / 358 ms |

Unchanged builds were 46-48% faster and edited builds 34-38% faster in this run.
Cold timings differed by less than 4%; this is not a cold-build
speedup claim. Executable sizes were identical before and after: 264,648 bytes
for hello and 286,152 bytes for the function workload, including edited builds.
These are local observations, not a Blood comparison, Apple Silicon
measurement, or a performance guarantee.

## Async calls

These checks compare `async` with OS threads. They also compare the new
compiler with the original compiler:

```sh
bash .groundwork/scripts/check-async.sh progress
bash .groundwork/scripts/check-async.sh memory
bash .groundwork/scripts/check-async.sh server
bash .groundwork/scripts/check-async.sh existing
```

| Check | It passes when |
| --- | --- |
| `progress` | One worker serves client B before client A sends data. Each supported wait lets another task run. |
| `memory` | An async task uses less physical memory than an OS-thread task, at 64 and 256 live jobs. 10,000 waiting tasks complete. |
| `server` | The async server sustains more requests each second than the `spawn` server. Replies are correct and memory is stable. |
| `existing` | Existing programs give the same output. No measurement has a repeatable loss. |

Set these variables if the defaults do not apply:

| Variable | Default |
| --- | --- |
| `PEAR_BIN` | The script builds `target/release/pear` and the scheduler. |
| `PEAR_REFERENCE_BIN` | `.groundwork/tmp/llvm-reference/src/target/release/pear` |
| `PEAR_CLANG` | Clang 20 from Homebrew or `PATH` |
| `GROUNDWORK_EVIDENCE_DIR` | `.groundwork/tmp/async-evidence/CHECK` |

Build the reference compiler from the commit before the change. Use the
release profile. Only `server` and `existing` use the reference compiler.

Run one check at a time on a quiet host. `server` and `existing` need a load
average of at most half the processor count. A full run waits up to five minutes
for this load. A smoke run does not wait. If the load stays too high, the check
continues but its result is inconclusive. `result.json` records the first load
as `load_initial` and the load at the start of the work as `load_before`.

Exit code 0 is a pass, 1 is a failure and 2 is inconclusive. A missing compiler
is always inconclusive. Use `--smoke` for a short test of the driver. Use
`--control` to put the same implementation on each side: OS threads, or the
original compiler for `existing`. Neither mode can pass.

`server` applies 16 to 1,024 clients to a new server in each run. One quarter of
the clients send data slowly. The rate is the best step that has no errors and
meets the response limit. Five separate `spawn` runs at 64 clients set that
limit before the comparison. The result uses 30 paired rounds.

A slow client waits 20 ms between the two parts of its request. The client
subtracts this intentional delay from the response time. Thus, p99 does not
include it.

`existing` alternates the compilers in two batches. A loss counts if the 95%
interval excludes zero in both batches. For size, each increase is a loss.

## Regular expressions

Use the [regex benchmark](../docs/regex.md#reproduce-the-comparison) to
compare scalar prefix scanning with NEON on Apple Silicon and other
little-endian ARM64 targets, or SSE2 on x86. It checks each result and
reports median search times. Patterns without a prefix report only the
general matcher (NFA) time, without a SIMD comparison. The separate capture case
includes result construction, checks and cleanup. Neither case times the CLI
or compilation.
