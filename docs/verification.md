# Finite verification

Call `pear_verifier::verify(&checked_program, state_limit)`. Each result has one
status:

- `proved`: The search visited all reachable states and each safety property
  held.
- `violation`: A reachable state failed a property. `trace` gives the start
  state and the events that reach the failure.
- `incomplete`: The search cannot give a general guarantee. Read `reason`.

Every required model needs a `proved` result with its canonical `module.Model`
name. A missing result or a wrong name stops execution. A program with no
required models can have no proof results.
`reachable` counts each distinct stage and value combination. It includes
zero counts. A zero count means that the stage is unreachable in this model.
It does not prove that a user can complete a task.

The quiz with scores from 0 through 100 and a passing score of 80 has 123
reachable states: 1 Answering, 101 Scored, and 21 Completed. A passing score of
79 gives a counterexample at Completed(79). A guard that is always false gives
102 states and `0 Completed (unreachable)`.

## Supported finite expressions

The engine reads the checked AST. It does not run a language backend. It
enumerates event parameters, tests refinement predicates, evaluates guards,
calls pure function bodies, and checks `always` properties after each event.
It uses breadth-first search and removes duplicate states.

Domains can be `Bool`, `Unit`, or bounded integer refinements. Refinement aliases
can refer to other finite refinements. Bounds are candidate values; each value
must also pass the actual predicate. Recursive or unbounded domains are
incomplete. Natural domain bounds must fit a signed 64-bit integer. Natural
arithmetic uses checked unsigned 64-bit values. Mixed signed and unsigned
arithmetic is incomplete; numeric comparisons are exact.

Expressions can contain integer, Boolean, string, unit, and tuple values.
The engine supports checked integer arithmetic, comparisons, Boolean operators,
pure calls, immutable local bindings, returns, `if`, and finite `match`.
Pure calls cannot have effects, failure contracts, mutable parameters, or
ownership transfers. Recursive calls, floating point, loops, mutable local
statements, collections, and other unsupported expressions are incomplete when
the search needs them. A `return` inside a value-producing `if` or `match` is
also incomplete. Use statement `if` branches for early returns in model
functions. This engine does not perform I/O.

Only `always` safety properties are supported. Stage patterns bind their
arguments for the property, as in `Completed(s) implies s >= 80`.
An unknown value or a failed arithmetic operation makes the search incomplete.

The state limit also bounds each parameter domain and each event's Cartesian
parameter product. A separate work budget allows at most `1024 * state_limit`
expression and search steps. Reaching either limit is incomplete. A limit of
zero is incomplete. A search that visits exactly the state limit can still
prove a property if no new state remains.

## Incremental results

`IncrementalCache::prepare` loads previous checker outputs. It maps their
NodeIds to the unchanged current function AST. The checker must validate
inferred contracts before it skips analysis. A signature, import, type, or
global context change conservatively stops this reuse.

`IncrementalCache::verify` loads each matching proof result and skips its search.
It repeats proofs after body, transitive body, refinement, state, property,
required-status, or limit changes. It stores the exact result, including
counterexamples and incomplete outcomes. It reports checker reuse only from
the checker's actual skip record.

`IncrementalCache::update` is the compatibility entry point. It performs the
same proof queries with a state limit of 100000 and returns query names.
Do not call it after a separate proof search to measure proof reuse.

Fingerprints use SHA-256 and normalized syntax. They omit NodeIds and source
positions. Type, body, proof, and target-specific code keys are separate.
Bundled Pear library bodies use the same dependency queries as application code.
Prototype queries use their checked canonical target, such as `String.replace`.
An edit to that body invalidates dependent caller code for each target.
`IncrementalCache::fingerprints` supplies code inputs to a backend. A matching
code hash alone does not claim that a compiled artifact was reused.
These dependency hashes do not include compiler options, toolchain identity,
or the runtime ABI. A backend artifact cache must add those inputs and the
generated code before it can reuse compiled output. This crate does not store
compiled artifacts and never reports a `code:` query as reused. Backend
artifact reuse is a separate README 12 requirement; these checks do not
establish it.

The cache stores a version 3 `queries.json` with a payload checksum. Versions 1
and 2 predate current linear-type or callable-contract metadata and cannot
authorize reuse. An empty deserialized contract set is not validated erasure.
The checker
must still rebuild current linear-type metadata when it skips a function body.
Writes
replace the file after serialization. Invalid data and I/O failures give P501.
Remove the affected cache directory to rebuild a damaged cache.

## Import lint

`pear_verifier::lint(&program)` reports P601 warnings for unused alias and named
import bindings. It follows block scopes, parameters, patterns, and type
annotations. Each warning uses the import statement's range because the AST
does not retain a separate range for each imported name.

The checker reports warning P602 when `+` joins text and a Secret. The result
contains the redacted label.

The CLI sets warning exit policy. A warning is not a semantic error.

## Checks

Run `cargo test -p pear-verifier`. The Groundwork check is `verifier-tests`.
The independent TLA+ models under `verification/tla` check separate
abstractions. They do not replace the Pear AST search.
