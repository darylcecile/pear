# Finite TLA+ models

These models check rules from the Pear proposal. They do not check compiler
code. They do not prove that the Rust compiler or runtime is correct.

Run this command from the repository root:

```sh
bash .groundwork/scripts/check-tla.sh
```

The script needs Java, Bash, curl, sha256sum, and timeout. It downloads the
official TLA+ tools 1.8.0 jar. It checks the pinned SHA-256 before each run.
The jar stays in the ignored `.groundwork/tmp/tla-tools/1.8.0/` directory.
No global installation is required.

The checksum comes from the `tla2tools.jar` asset in the
[official release](https://github.com/tlaplus/tlaplus/releases/tag/v1.8.0).
It is
`660e7b331afbf57249801377f8352d12d953c838bf94e1dedd6b4c42bc6766c8`.
Upstream replaced this asset on 2026-12-27. The script stops if it changes
again. Compare a new asset with the release API and the tag before you update
the checksum.

## Quiz

`Quiz.tla` has one attempt. A submitted score is an integer from 0 to 100.
The initial score is 0. It has no meaning before submission.

`Quiz.cfg` sets the guard to 80. The invariant uses a separate literal 80.
The complete search must find 123 states:

- One state is `Answering`.
- 101 states are `Scored`.
- 21 states are `Completed`.

`QuizMissingGuard.cfg` sets the guard to 0. This admits every valid score.
TLC must report a violation of `PassingCompletion` and return status 12.
The log retains the counterexample.

`QuizBlocked.cfg` sets the guard to 101. The invariant still holds.
The complete search must find 102 states and no `Completed` state.

Safety and reachability are separate checks. State counts show that completion
is reachable. They do not show that each execution completes. The model permits
an attempt to wait forever.

## Ownership

`Ownership.tla` has one allocation, two owner names, two read borrowers, and one
mutable borrower. It checks these rules:

- One name owns a live allocation.
- Read borrows can overlap.
- A mutable borrow excludes all read borrows.
- A borrow keeps the owner unchanged.
- `take` needs exclusive access and invalidates the old owner.
- Release needs exclusive access and follows the current owner.
- Release occurs at most once.
- A borrow cannot outlive the allocation.

A name cannot become an owner again after `take`. There is no new allocation
after release. This bounds the search. Borrow-end actions stand for last use.
The model does not find last use in source code. It has no fields, nested
borrows, pointers, allocator, destructor body, or memory layout.
The current owner is one field, not a simulated memory address. Each action is
atomic. The model does not check an allocator for duplicate owner handles.

The script also checks that two readers, a mutable borrow, and release by the
new owner are reachable. These checks prevent a model that blocks every
operation from passing without notice.

## Structured tasks

`Tasks.tla` has one scope and at most two tasks. Each task can start once.
No task can start after joining or cancellation begins. `await` observes a
stopped task. It is optional. Scope exit waits for all started tasks.

The first failure requests cancellation of each running sibling. A cancellation
request does not mean that the task has stopped. A requested task can succeed,
fail, or acknowledge cancellation. The first failure stays unchanged.
Each action is atomic. Recording a failure and requesting sibling cancellation
happen in one action. `await` records an observation, not a blocking call stack.

`Tasks.cfg` checks safety without fairness. `TasksLive.cfg` also checks eventual
exit. That second check assumes weak fairness for scope close, task settlement,
and scope exit. In particular, each running task must eventually stop.
The model does not prove that a real blocking operation responds to cancellation.

The script checks paths that join both successful tasks without `await`.
It also checks exit after one failure and one acknowledged cancellation.

There are no nested scopes, returned values, effects, shared data, real threads,
or scheduling costs in this model.

This model keeps the rule for `spawn`: the first task failure requests
cancellation. The next two models add the rules for `async` calls.

## Async groups

`AsyncGroup.tla` has one group and at most two calls. The group is automatic or
a written scope. An automatic group accepts only `async`. A written scope also
accepts `spawn`, so the model includes mixed groups.

The model keeps three events separate:

| Event | Action | Effect |
|---|---|---|
| A call returns `Err`. | `AsyncErr` | Stores the result. Siblings continue and new calls can start. |
| The body gets the result. | `Observe` | Marks the result as observed. |
| The error leaves the body. | `Propagate` | Records the group error and requests cancellation. |

A normal end or an early successful return requests no cancellation. The group
waits for each call, including a call with a dropped handle. It then releases
the owners and exits. If no error failed the group, it reports the first `Err`
that the body did not observe. It does not report an observed `Err` again.
Here, "first" means the order in which the calls returned.

A `spawn` error fails the group immediately. The first group error stays
unchanged. A stored `async` error is not a group error before exit.

## Async waits

`AsyncWait.tla` has one task, two workers and at most two waits in the task body.
A host event or a cancellation request can come before or after the task gives
up its worker. The model checks these rules:

- A task that waits has no worker.
- An early event is remembered. The task then goes back to the ready queue.
- The first event completes a wait. A late event changes nothing.
- One worker at most runs the task.
- A cancellation request completes a wait in the body. It does not complete
  the task or interrupt cleanup.
- Cleanup starts to release resources only when no host operation uses the
  buffer. It gives up its worker while it waits for the host.
- Resources are released once, in reverse order. The frame is released last.

`Resume` has no guard against a second worker. The exclusive resume must follow
from the queue rules.

A settled call in `AsyncGroup.tla` stands for a finished task in
`AsyncWait.tla`. TLC does not check this link between the models.

## Checks for the async models

`AsyncGroup.cfg` finds 2,827 states. `AsyncWait.cfg` finds 4,551 states.
The `Live` configurations use the same states and add weak fairness:

- `AsyncGroupLive.cfg` checks that the group exits. It assumes that the body
  ends and that each call settles.
- `AsyncWaitLive.cfg` checks that a completed wait resumes and that a cancelled
  task is released. It does not assume that a socket becomes ready or that a
  timer expires. It assumes that the host stops an abandoned operation.

Each model has a `Defect` constant. The script sets it to add one defect.
TLC must then report the named invariant and return status 12:

| Defect | Violated invariant |
|---|---|
| `err-cancels`: a stored `Err` cancels a sibling. | `CancellationHasCause` |
| `early-release`: owners are released before the join. | `OwnersOutliveTasks` |
| `lost-error`: an unobserved `Err` is not reported. | `NoSilentError` |
| `lost-wake`: an early event is forgotten. | `NoLostWake` |
| `wake-running`: an event queues a task that still runs. | `OneWorkerPerTask` |
| `early-release`: a request releases the frame. | `ReleaseAfterCompletion` |

The script also checks that ten important states are reachable. Examples are an
exit after both errors are handled and a late event after release.

These models have no nested or recursive groups, runtime faults, locks, Replay,
work stealing order, task budgets or early release of completed calls. They do
not check the contents of a buffer that two waits share. They do not check the
atomic operations or memory order that a real scheduler needs.

## Evidence and limits

Set `GROUNDWORK_EVIDENCE_DIR` to save logs in a chosen directory.
Without it, the script creates a run directory in `.groundwork/tmp/tla-runs/`.
Each run saves the Java version, exact commands, TLC logs, state dumps, and a
short summary. The script removes only its own intermediate state.

Each TLC run has a 90-second limit and a 512 MiB Java heap limit.
A timeout, parse error, unexpected violation, or incomplete search fails the
script. Only the missing guard and the six async defects must fail.

Finite model checks do not measure compiler test coverage. They do not establish
the requested 95% code coverage. TLC uses state fingerprints; its logs report
the estimated collision risk.
