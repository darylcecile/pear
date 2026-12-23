# Finite models and incremental queries

## Journey

Run `cargo test -p pear-verifier` through `verifier-tests`. The tests construct
checked ASTs and execute the actual model engine. The quiz cases assert 123
states, 21 completed states, guard removal, threshold 79, zero completions,
trace contents, and incomplete outcomes. Cache tests execute cold and warm
queries, reopen the persisted file, edit transitive function bodies, and check
the resulting proof and query lists. Import tests assert lexical shadowing and
diagnostic ranges.

The parser/checker integration case parses the quiz, checks it, persists its
results, changes the passing threshold to 79, and calls the real incremental
checker. It asserts an actual skipped caller type query and a new counterexample.
Proof-gate tests require matching canonical model names across the entry module
and imported modules, including persisted cache hits. Missing or wrong-name
records fail the gate. Empty results are allowed when no model is required.

Public entry points live in `crates/pear-verifier/src/lib.rs`.
`model.rs` owns pure expression evaluation and finite breadth-first search.
`cache.rs` stores query outputs, computes deterministic dependency fingerprints,
and remaps unchanged function outputs to new NodeIds.
`lint.rs` visits import bindings and lexical scopes.

## Decisions

- A finite safety proof is not a liveness claim. Report zero reachable stages.
- Unknown behavior and exhausted budgets are incomplete, not proved.
- The model engine is not a runtime backend.
- Reuse means a cached proof was loaded or the checker actually skipped work.
- Hash equality alone does not establish type-check or code-generation reuse.
- Type context invalidation is conservative. The checker remains responsible
  for validating newly inferred signatures before it skips a candidate body.
- Each named import has a separate warning with the containing statement range.

See [verification limits](../../docs/verification.md) and the
[shared API](architecture.md#models-and-incremental-checks).
The CLI owns the end-to-end check pipeline and benchmarks.
Workspace coverage includes every verifier source file; do not exclude files.
The optional `verifier-coverage` check is a targeted measurement, not a replacement
for the required workspace gate. Set `LLVM_COV` and `LLVM_PROFDATA` to tools that
match rustc. Its script includes the test executables and product archive
objects and checks both line and region coverage at 95 percent.
