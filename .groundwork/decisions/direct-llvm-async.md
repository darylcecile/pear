# Direct LLVM lowering and async tasks

- Status: accepted. Conformance and performance need a saved run. This record
  makes no performance claim.
- Supersedes: the C lowering in [LLVM backends](llvm-backends.md) and in the
  [Rust compiler foundation](rust-compiler-foundation.md).
- Extends: G09 and G10 in [language gaps](language-gaps.md), and the task rules in
  [checker call contracts](checker-call-contracts.md).

## Decision

### Lowering

Lower checked Pear code to typed blocks, check the blocks, then build LLVM IR
with `llvm-sys`. Do not generate C for Pear code. Keep the C runtime and its
value representation. Clang compiles that runtime and links native executables.
LLVM ORC, native and WASI output use the same blocks.

`BuildArtifact` is format version 2. It has `path`, `target` and `llvm_ir`.
It does not have `generated_c`.

### Pauses

Generate the pause, resume and cleanup paths in the blocks. Do not use LLVM
coroutines or a separate native stack for each task. Generate a resumable
version only for functions that can pause and that an `async` call can reach.
A normal call keeps the ordinary version.

### Language

`async` goes before a call, not before a function declaration. It returns
`Task[T]` or `Task[Result[T, E]]`. The function, method, callback or script owns
the task. A written `scope` in the same function takes ownership instead.
Every exit joins the tasks. No task becomes detached.

An `Err` from an `async` task is an outcome. It does not cancel other tasks.
An error that leaves the group requests cancellation. If the group ends without
one, it reports an error that no `await` observed. If there is more than one, the
task that finished first supplies the error. The start order and the source order
do not decide this. The caller must permit that error. A `Result` that a function
returns as data, without `fails`, is not an error for this rule.

`spawn` and `thread` still need a written `scope`, and their first failure still
cancels the group. Runtime faults remain fatal for all tasks.

### Scheduling

Native programs link `pear-scheduler` only if they contain an `async` call.
WASI uses one cooperative worker. It gives concurrency, not parallelism.
A lock belongs to a task, not to an OS thread, because a task can continue on a
different worker.

## Reason

A second compiler from C to LLVM IR hides pause points and value lifetimes from
Pear. Typed blocks show both. The checker can then keep one set of ownership
rules for ordinary and resumed code.

Beginners do not have to change a function before they start it at the same time
as another call. The implicit group gives a safe default. An ignored task handle
cannot hide an error.

## Consequences

- LLVM 20 and Clang 20 remain necessary. `PEAR_CLANG` no longer affects Pear code.
- A tool that reads `generated_c` must use `llvm_ir`.
- A value that is live across a pause belongs to the task frame. Release it once
  on completion, error and cancellation.
- A source checkout must build `pear-scheduler` before it runs an async program.
- Generated IR has a private ABI. It can change between Pear versions.
