# Measure and improve performance

Choose one workload and one target. Record the input and expected output.
Check the result before you compare times.

## Choose what to measure

| Goal | Measurement |
| --- | --- |
| Faster edits | Time `pear check` with an empty cache, an unchanged file and one edit. |
| Faster compilation | Time fresh `pear compile` processes with cold, unchanged and edited inputs, using the same cache. |
| Faster scripts | Compare `execution.startup_seconds` and `execution.execution_seconds` in `pear run --json`. |
| Faster deployed programs | Compile once. Measure the executable separately from compilation. |
| Faster services | Measure requests after startup. Record the response size and the number of clients. |

```sh
pear run examples/cli.pr --json -- 20 -3 25
pear compile examples/cli.pr -O 2 -o sum
./sum 20 -3 25
```

Both programs must produce `42`. Use a larger input to measure repeated work.
Repeat each measurement under the same conditions. Compare medians.
The first call to a function in `pear run` can include LLVM compilation.
Do not treat this time as the cost of every call.
See the [benchmark method](../benchmarks/README.md).

## Avoid unnecessary work

- Read arguments once. `cli.args()` creates a list on each call.
- Borrow with `ref` for a read. Use `mut` for an update to one owner.
  Use `take` when the caller no longer needs the value.
- Use `with` for an independent object, not to read one field.
  It copies nested data and cannot copy a socket.
- Use `for` to visit values once. It does not copy the collection.
  It also does not copy the elements if the loop body cannot change them.
  `data.iterator` makes a separate snapshot.
- Write `for n in data.range(a, b)` directly. It counts without a list.
  `let numbers = data.range(a, b)` creates the list.
- Build long text with a [builder](standard-library.md#builders), not with `+` in a loop.
- Read a large file through a [stream](standard-library.md#stream-a-file) to keep
  memory use small.
- Convert text to bytes once when a protocol needs a byte count.
  Do not use the number of Unicode characters for a network length.
- Compile a [regular expression](regex.md) once, outside the loop.
  Use `is_match` for a yes or no. Use `captures` only to extract fields.
  Keep a fixed ASCII prefix when the format permits it. This can let the
  runtime skip many positions in one step.

For example, keep the controller and the listener outside the accept loop.
Keep request data inside the loop so that each iteration releases it.
See the [service example](../examples/web/main.pr).

## User interface targets

These are design targets for [`std.ui`](ui.md), not measured results.

| Situation | Target |
| --- | --- |
| 1,000 widgets, one change | At most 4 ms of CPU time for each frame in a release build |
| `LazyColumn` | The cost depends on the visible rows, not on the length of the list |
| No events | No frames and no Pear code |
| Hover, press, focus, scroll, text cursor and animation | No Pear code, unless a `LazyColumn` needs new rows |

A change runs your view again, but the host keeps the previous result.
It repeats layout and drawing only for a changed result.
Keep views small. For a long list, use `LazyColumn` before you use `cached view`.
See [when to use each tool](ui.md#performance).

## Use concurrency for independent work

Start independent operations before you wait for their results.
Starting one task and immediately waiting for it cannot overlap two operations.
Use [`async`](async.md) for calls that wait, such as file reads and requests.
Starting a task takes time. Read-only task arguments can require copies.
Limit the number of active tasks. Use a `scope` to finish one group before
you start the next.
Do not use `async` for a short calculation. Measure before you replace a loop
with tasks.

For a bounded batch of byte records, see the native
[price pipeline](../examples/price_pipeline.pr). It projects one numeric field
per JSON line, preserves number spelling, and writes results in input order.
Workers return owned bytes. Only the caller writes to the output stream.
For small records, compare the same projection in a plain loop before using a pool.

```sh
pear compile examples/price_pipeline.pr -O 2 -o prices
printf '%s\n' '{"price":-0}' '{"price":2.50}' | ./prices
```

Expect `-0` and `2.50` on separate lines. Invalid records produce a diagnostic
on stderr and a nonzero status. The example reads up to 256 records per batch.

## Keep builds predictable

Use `pear check` while editing. It skips backend compilation.
Keep the same entry path and cache directory between checks.
Change a function body without changing its public contract when possible.
Callers can reuse type checks even if a dependent proof must run again.

For an edit-compile-run loop, keep the same backend cache as well:

```sh
pear compile main.pr --cache-dir .pear-cache -o ./main
# Edit a function body, then repeat the same compile command.
pear compile main.pr --cache-dir .pear-cache -o ./main
./main
```

Pear reuses unchanged function artifacts and memoizes toolchain content digests
across fresh compiler processes. It does not reread the large LLVM library on
every warm build. Tool changes invalidate those digests; source and ABI changes
still invalidate affected code. Type, ownership, effect and required-proof
checks remain in force. See [persistent artifacts](backends.md#persistent-artifacts)
for invalidation and cache recovery.

The [compilation benchmark](../benchmarks/README.md#native-compilation) measures
the complete command through linking, checks every executable's output and
records its size. Report cold and warm results separately. This cache improves
repeated builds, not the first runtime compilation, and does not trade larger
executables for speed.

Compiled programs contain only the functions and runtime services they can reach.
Importing a module does not add its unused functions to the executable.
See [compiled output](backends.md#compile).

Use `pear expand` to inspect repeated generated work.
A macro can add many functions. It does not make their bodies free to run.
Prefer a shared function when only the data changes.
Compare generated code with the same operation written by hand.
