# Formal models

## Scope and decision

Status: accepted for this workstream.

Keep the TLA+ models independent of compiler ASTs and Rust implementation
details. A finite model can validate the proposed rules without hiding a
compiler defect behind a shared implementation. The consequence is explicit:
these results are not compiler correctness or code-coverage results.

Use the official TLA+ tools 1.8.0 jar and pin its release-asset SHA-256.
Keep the jar in the ignored `.groundwork/tmp/tla-tools/1.8.0/` cache.
The script verifies it on every invocation. This does not install global tools.
The checksum is supplied by the official GitHub release API, not by an
independent signature authority.

Upstream replaced the 1.8.0 asset on 2026-12-27, so the first pinned checksum
could no longer be downloaded. The current pin matches the release API. The
revision in the jar matches the `v1.8.0` tag, commit `52a6ba2`. The release is
not immutable. A later replacement makes the driver fail until a person checks
the new asset.

## Journey

Start from the repository root with Java, Bash, curl, sha256sum, and timeout on
PATH. Network access is required only when the pinned jar is absent.

Run `bash .groundwork/scripts/check-tla.sh`, or run the `formal-models` check
through the real Groundwork CLI. The driver writes evidence to
`GROUNDWORK_EVIDENCE_DIR` when present. Standalone runs create an ignored
`.groundwork/tmp/tla-runs/<run>/` directory.

The driver performs 16 TLC runs:

1. Quiz safety with a guard of 80; require all 123 states and 21 completions.
2. Quiz safety with a guard of 101; require 102 states and no completions.
3. Missing-guard quiz; require exit 12 and a `PassingCompletion` counterexample.
4. Ownership permissions, transfer, and release safety.
5. Structured task safety without fairness.
6. Structured task eventual exit with explicit weak-fairness assumptions.
7. Async group safety, then eventual exit in a separate fair run.
8. Three async group defects; require exit 12 and the named invariant for each.
9. Async wait safety, then resume and release in a separate fair run.
10. Three async wait defects; require exit 12 and the named invariant for each.

It additionally inspects state dumps for concurrent read borrows, exclusive
mutable borrowing, cleanup by the new owner, successful implicit joining,
and cancellation followed by joining. For `async`, it requires handled errors
with a successful exit, a discarded error, a propagated error, a mixed group,
an early event, late events, and a cleanup wait without a worker.

## Assertions and assumptions

The quiz invariant spells out 80 separately from the configurable guard.
Reachability comes from the complete state dump; it is not inferred from a
safety result. A blocking guard intentionally demonstrates vacuous safety.

The ownership model has one allocation, two owner names, two read borrowers,
and one mutable borrower. Each owner name can be moved from at most once.
The model abstracts last-use analysis as explicit borrow-end actions.
Release and take action properties check pre-state exclusivity.

The task model has a single scope and two task slots. Cancellation requests and
acknowledgements are distinct. Safety does not depend on scheduling fairness.
Liveness assumes the scope closes, every active task eventually settles, and
an enabled exit eventually executes. A host operation that never stops is
outside that liveness assumption.

The async group model separates a returned `Err`, its observation, and its
propagation. Only propagation or a `spawn` failure requests cancellation.
The async wait model covers one task and two workers. Its fair run assumes that
the host stops an abandoned operation, not that an I/O event arrives.
The two models are not composed. The driver writes each defect configuration
to the evidence directory.

Full assumptions and excluded implementation details are in
[`verification/tla/README.md`](../../verification/tla/README.md).

## Evidence review

Inspect `summary.txt`, `tooling.txt`, `commands.txt`, the `.log` files, and
the `.dump` files. The invalid-guard log and the six defect logs must contain a
real counterexample. All other logs must report complete checking with no errors.
An unexpected exit code or error fails the driver. A timeout is not a proof.

Use the invocation's returned Groundwork run ID to inspect its saved report.
Do not use another concurrent invocation's latest pointer.
