# Benchmark measurements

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

Process startup is not program execution time.
The execution sample includes first-call compilation.
It is not a steady-state machine-code measurement.
Build time is not part of these measurements.
The harness does not claim native or Wasm execution timings.
The acceptance test runs those targets and checks their output separately.

## Regular expressions

Use the [regex benchmark](../docs/regex.md#reproduce-the-comparison) to
compare scalar prefix scanning with NEON on Apple Silicon and other
little-endian ARM64 targets, or SSE2 on x86. It checks each result and
reports median search times. Patterns without a prefix report only the
general matcher (NFA) time, without a SIMD comparison. The separate capture case
includes result construction, checks and cleanup. Neither case times the CLI
or compilation.
