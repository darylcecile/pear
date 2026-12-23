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
`b6cd3c359d6b9f5ee8af6699fb8e0e87606cbbff644954fbe79fd8f4b68da6f7`.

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

## Evidence and limits

Set `GROUNDWORK_EVIDENCE_DIR` to save logs in a chosen directory.
Without it, the script creates a run directory in `.groundwork/tmp/tla-runs/`.
Each run saves the Java version, exact commands, TLC logs, state dumps, and a
short summary. The script removes only its own intermediate state.

Each TLC run has a 90-second limit and a 512 MiB Java heap limit.
A timeout, parse error, unexpected violation, or incomplete search fails the
script. Only the named missing-guard violation is an expected failure.

Finite model checks do not measure compiler test coverage. They do not establish
the requested 95% code coverage. TLC uses state fingerprints; its logs report
the estimated collision risk.
