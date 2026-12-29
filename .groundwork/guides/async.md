# Async verification

The decision is `.groundwork/decisions/direct-llvm-async.md`. User rules are in
`docs/async.md` and section 06 of `docs/language.md`.

## Owners

| Area | Path |
| --- | --- |
| Syntax | `crates/pear-parser/` |
| Types, errors and loans | `crates/pear-checker/src/{expressions,statements,ownership,call_contracts}.rs` |
| Pause selection and frames | `crates/pear-backend/src/lower/{pauses,frames}.rs` |
| Groups, outcomes and locks | `runtime/pear_task.c` |
| Files, sockets, HTTP and processes | `runtime/pear_wait.c` |
| Worker pool | `crates/pear-scheduler/`, `runtime/pear_scheduler.h` |
| Group and wait models | `verification/tla/Async*.tla` |

## Beginner journey

Build the compiler and the scheduler with the same profile. Then run the
examples from the repository root:

```sh
cargo build --locked -p pear-cli -p pear-scheduler
export PATH="$PWD/target/debug:$PATH"
pear run examples/async/read_two.pr
pear run examples/async/methods.pr
pear run examples/async/wait_group.pr
pear check examples/async/error_two_writers.pr
pear check examples/async/error_short_borrow.pr
```

| Example | Result |
| --- | --- |
| `read_two.pr` | `The Moon`, then `Mia` |
| `methods.pr` | `Moon`, then `7` |
| `wait_group.pr` | `Hello, Mia`, then `Everyone is here` |
| `error_two_writers.pr` | `P204` at the second photo, with a note at the first task |
| `error_short_borrow.pr` | `P203` at the `async` call |

`examples/expected.json` contains the same cases for the CLI acceptance test.
Run the positive examples with ORC, native and WASI. `read_two.pr` needs live
files, so WASI must print `Untitled` and `Unknown author` instead.

## Behaviour to verify

- One task Err does not stop a sibling. `try await` that leaves the group
  requests cancellation and waits for cleanup.
- Group exit reports the unobserved error from the task that finished first, not
  the task that started first. It keeps the type and payload.
- A `Result` that a function returns as data, without `fails`, is not reported.
- Every value in a paused frame is released once on success, error and
  cancellation.
- WASI runs `async` tasks on one worker. `spawn` and `thread` report a
  capability error.

## Progress

A task that waits must release its worker. Set `PEAR_WORKERS=1` and check each
supported wait: sleep, join, lock, file, socket, HTTP and process. A loop must
also let another task run. `runtime/tests/waits.c` checks the native waits.

## Memory

Compare physical memory per live task with `std.concurrency.thread` for the same
work. Include the shared workers.

## Server

Serve two clients with one worker. Do not let client A send data until client B
gets its correct reply. Control the test with socket data, not a fixed delay.

The `async-progress` check does this. To try a server by hand, build the native
program that the `async-server` check uses:

```sh
pear compile benchmarks/async/server_async.pr -I examples/web -O 2 -o target/server_async
PEAR_WORKERS=1 target/server_async 2
```

The server prints its port. In a second terminal, replace `PORT` and send two
requests:

```sh
curl --noproxy '*' http://127.0.0.1:PORT/health
curl --noproxy '*' http://127.0.0.1:PORT/health
```

Each request returns `ok`. The server then prints `served 2` and ends.

## Existing programs

A program without `async` must not link the scheduler. Its output and its normal
calls must not change. Compare existing workloads with the baseline.

See `benchmarks/README.md` for the measurement procedure.
Do not claim a performance benefit without a saved measurement for the same
candidate and workload.
