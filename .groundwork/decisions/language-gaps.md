# Operational syntax for complete Pear examples

- Status: coordinated implementation contract; scoped local evidence is listed in
  `docs/proposal-coverage.md`. Final consolidated acceptance remains pending.
- Scope: README sections 01–12, language reference, and conformance fixtures.
- Sources: `README.md`, `.groundwork/plans/original-request.json`, and the
  architecture contract in `.groundwork/guides/architecture.md`.
- Owner: language-reference worker; compiler contracts can supersede choices.
- Coordination: the architecture worker accepted state calls, error classes,
  success wrapping, and the combined recording manifest on 2026-12-23.
  It also fixed refinement errors, empty string search, lint warning status,
  noncopyable result ownership, constructor transfers, and task loans.
  The published Rust architecture guide records these choices.

## Reason

The proposal contains partial examples. Some inputs, declarations, and operation
forms are omitted. Complete fixtures need bounded choices. The choices below
do not authorize additional language features. They do not establish conformance.

## Choices

| ID | Gap | Bounded choice | Consequence |
| --- | --- | --- | --- |
| G01 | `Text` and `String` coexist. | `Text` aliases `String`. | The Label example and String methods use the same text type. |
| G02 | Fields are not declared in `Label`. | Constructor parameters create fields of the same names and types. | No separate field syntax is needed for proposal examples. |
| G03 | State construction is absent. | `QuizAttempt()` creates its `start` stage. | A source program can create an initial owner. |
| G04 | `Submit` invocation is absent. | `Submit(take attempt, score)` consumes the state first, then accepts event arguments. | Event syntax matches the existing `Continue(take attempt)` example. |
| G05 | Event return types are implicit. | An unguarded event returns its next stage. A guarded event returns `Ok(next)` or `Err(unchanged)`. | Guard refusal preserves ownership, not the old binding. Invalid known stages remain compile errors. |
| G06 | User error construction is absent. | Use an ordinary class and `Err(ErrorValue(...))`. A successful expression in `T fails E` supplies the success value. Explicit `Ok` and `Err` results are not wrapped again. | No exception syntax or additional `error` declaration is added. |
| G07 | Result arm scope is implicit. | `Ok(name)` and `Err(name)` bind payloads only in their arms. A result match must handle both variants. Noncopyable payload extraction consumes the result. | Refusal payloads and typed errors stay distinct. Consumed result bindings cannot be reused. |
| G08 | Script failure handling is absent. | Top-level `try` terminates the script with nonzero status on `Err`. | The README Replay and task scripts need no fabricated enclosing function. |
| G09 | Spawn lifetime is not written. | [Direct LLVM lowering and async tasks](direct-llvm-async.md) adds `async` with an implicit group. A spawn still needs an active scope. A task handle cannot leave the group. Join all children on every exit. | No detached task feature is added. |
| G10 | Simultaneous task failures have no ordering. | Keep the first recorded domain-error payload; request cooperative cancellation and join all children. Keep genuine runtime faults in the separate fatal channel defined by G30. | This rule applies to `spawn` and `thread`. [An `async` Err](direct-llvm-async.md) does not cancel its group. Tests cannot assume a fixed scheduler order. A later domain error or canceled sibling does not replace the first domain error. |
| G11 | Module search roots are absent. | A fixture module name maps to a path under the entry directory. The standard-library resolver supplies `std` modules. | All user modules remain under `examples/modules/`. Package management remains outside this decision. |
| G12 | Recording data is unspecified. | Use version 1 UTF-8 JSON with `calls`, effect, operation, arguments, and one `Ok` or typed `Err` result. Match and consume the next unused matching entry. Decode against the checked result/error descriptor. | Replay never reads live data for a miss. Missing entries, absent providers, and invalid typed values cause context failure before user result handling. Valid recorded domain errors remain catchable. Concurrent consumption needs synchronization. |
| G13 | Recording capture is unspecified. | `pear run file.pr --record recording.json` captures actual effect results. It includes tasks and global destructors. | This supersedes the initial fixture-only decision. Capture performs live I/O; recording failures return nonzero; unsupported values are not fabricated. |
| G14 | Integer widths and overflow are unspecified. | Follow the Rust core contract: checked signed 64-bit `Int` and unsigned 64-bit `Nat`. | Overflow must report failure rather than silently wrap. |
| G15 | Error codes other than the sample `P104` are unspecified. | Keep semantic categories in the manifest; the CLI acceptance test maps them to implemented diagnostic codes. | Categories remain requirements, not code names. Text/JSON diagnostics share the same underlying diagnostic. |
| G16 | Refinement-check error name is unspecified. | `Score.check` returns `Result[Score,std.data.RefinementError]`. Import `std.data.{RefinementError}` to permit it in `fails`. | P104 suggests `try` only when this canonical error is permitted; otherwise it suggests `match`. |
| G17 | Search ordering is unspecified. | Assert a valid violating path and score, not the illustrative score 42. | Exhaustive checking is required; one selected example is not proof. |
| G18 | No-argument check input is unspecified. | `check`, `lint`, and `fmt` select current-directory `.pr` files without recursion. `run` and `compile` use `main.pr`, or the sole `.pr` file when absent. | Ambiguous or missing source selection is an error. No project-file syntax is added. |
| G19 | Warning exit status is unspecified. | Lint warnings alone keep exit status zero; syntax and type errors do not. | The architecture worker confirmed this choice. |
| G20 | An empty String search is unspecified. | Insert the replacement once at the start without changing the receiver. | This is replacement of the first empty match, not repeated insertion. |
| G21 | A finite-search limit needs an invocation. | The verifier takes an explicit limit; the CLI uses `--proof-limit 2`. The guarded model returns `incomplete`. | CLI tests apply the limit before check, ORC run, native compile, and wasm compile. The default limit is 100000. |
| G22 | Local name scope is implicit. | Bind names to their block or function. An inner block can hide an outer name without changing its binding. | `scopes.pr` expects 2 then 1; `error_scope_name.pr` rejects a local name after its block. |
| G23 | Constructor storage can duplicate an owned destructor-bearing value. | A constructor that stores a noncopyable value declares a `take` parameter. `Shelf(take item)` transfers the original item. | Destructor-bearing and nested linear values cannot be copied implicitly. Explicit `with` creates a deliberate independent object but rejects resources without independent-copy support. |
| G24 | `try`, `match`, and `await` can duplicate result payloads. | Move noncopyable payloads out once. Keep emptied wrappers and task handles safe to release. Reject another extraction from the consumed binding. | Copyable task outcomes can be read again; a noncopyable outcome keeps its original identity and one destructor. |
| G25 | Spawned read arguments can outlive their owners. | Snapshot copyable read arguments. Borrow noncopyable read arguments until child completion is awaited or the group joins. | The checker rejects escaping loans and conflicting access. Task capture does not clone a destructor-bearing object. |
| G26 | Compiled-function reuse needs an artifact contract. | Retain per-function LLVM IR for ORC and object files for native/wasm. Key artifacts by source, target/options, runtime/compiler identity, and transitive code fingerprints. | A hit skips that compilation step. ORC still materializes native code in each engine; AOT still links its output. Fresh NodeIds are not persistent cache identity. |
| G27 | Concrete stages need names in callable result annotations. | Use `Machine.Stage`, with payload types from the state declaration. Keep canonical machine/stage payload metadata separate from class fields. | Unknown stages and extra generic stage arguments are rejected. A provider cannot substitute another stage. Typed effect descriptors check the exact stage and payload. |
| G28 | Literal member types need context without changing existing storage. | Apply the expected type to fresh List/Set/Map/Tuple members, including nested literals. Keep the expected types on their checked nodes. | Fitting numeric literals can use Int context. Existing List[Nat] storage and bound Nat values do not widen to Int. Refinement and range failures remain errors. |
| G29 | Copyable String values can be confused with escapable read borrows. | A borrowed String return is rejected. `s + ""` creates independent owned text. A `take` String parameter can return its transferred owner. | No silent deep-copy return or blanket relaxation of P203 is added. The caller retains the source after copying, but loses it after `take`. |
| G30 | A child runtime fault can be confused with a domain error. | Preserve the fatal context message through both await ownership modes and implicit scope join. Never fabricate ConcurrencyError for a child fault. Always join children. | Valid domain errors retain identity and remain catchable. Canceled siblings cannot replace them. A genuine runtime fault remains fatal, even when a domain error started cancellation. |

## Recording and manifest relationship

The proposed `examples/expected.json` file contains `version` and `calls` for
Replay. It also contains conformance metadata. A reader must ignore unrelated
top-level metadata. Every example process gets a fresh recording cursor.
The programs use the explicit path `examples/expected.json` from the repository
root. No generated recording or external file is required.

The architecture worker accepted this open top-level shape. The Rust guide
makes `version` and `calls` authoritative. The runtime worker must preserve
that contract. Do not silently change source paths or weaken Replay.

New recording errors use the actual canonical class name and complete fields,
for example
`{"Err":{"type":"std.files.FileError","fields":{"message":"not found"}}}`.
The writer preserves the actual error message and custom error fields.
Replay also accepts the legacy `{"type":"std.files.FileError","message":"not found"}`
payload when the canonical error schema has exactly one `String` message field.
This is shape compatibility, not name normalization.
The coordinator approved canonical-only version 1 identities for I3.
This supersedes the earlier Files-only normalization of a short `FileError`
label. No legacy label fallback, nominal suffix matching, or field-validation
bypass is permitted.

Each typed effect call receives an immutable type-descriptor graph. Validation
checks the exact nominal name, field count, field types, and nested containers.
It reconstructs concrete numeric types and requires a unique union match.
It runs refinement checks outside Replay and recording locks.
Live valid results keep their original ownership identity. Invalid live owners
are released once. Invalid recording values never reach user `try`, `match`,
or capture as an invented typed result.

Lists, tuples, and sets use arrays. Bytes use `{"$bytes":[0,255]}`.
String-key maps use objects. Other maps use `{"$map":[[key,value]]}`.
A map whose only string key is `$map` also uses the pair form.
Objects use `{"type":"module.Class","fields":{"field":value}}`.
Known states use `{"type":"module.Machine","fields":{"__stage":"Stage","__payload":[value]}}`.
The descriptor checks the canonical machine, exact stage, and complete payload
tuple from checked state metadata. A compiled stage predicate runs through the
same typed boundary. Valid live state values retain their original identity.
Functions, tasks, and OS resources cannot be reconstructed.
The runtime-owned standard-library reference defines the complete format.

The coordinator also approved context-fatal missing entries and absent
providers. The original `replay-missing` fixture expected a catchable `Err`.
The original manifest used a short `FileError` recording label.
The CLI owner migrated both expectations. The new local run passed all 49 cases:
27 valid programs and 22 expected failures. Replay misses exit 4 with no user
output. Separate try/match assertions leave a real file unchanged.
This is an explicit contract correction, not a reason to weaken the decoder or
remove no-live-I/O assertions. Earlier passing evidence remains historical.

## Implementation boundaries and remaining verification

The [integrated correction decision](review-corrections.md) adds accepted
requirements I1–I6. The coordinator reports that Opus and Grok closed the bounded
review of N1, N2, and known-stage effects with no new findings.
These corrections strengthen the existing language contract; they do not add
permissive fallback behavior or a second interpreter.

- I1 checks provider operation shapes structurally. Parameter modes and types
  are invariant. Results satisfy the declared result, and errors are a subset.
  Generic operations must work for every declared type argument.
- I2 requires a real capability for custom effects while preserving private
  inference and the default Files provider.
- I3 decodes Replay results against checked nested result/error descriptors.
  The native runtime `typed_boundaries` group has passing component evidence.
  Canonical nominal identity is required. Unknown descriptors and invalid
  values stop execution before user result handling. Missing entries and absent
  providers are context-fatal under the explicit integration decision above.
  The migrated CLI checks also pass canonical error capture/replay, short-label
  rejection, and fatal misses before try/match. Final integrated compiler
  evidence remains pending.
- I4 requires exact instantiated mutable place types, including containers.
  Compound writes need an identity proof or complete enumeration of at most
  4096 bounded integer candidates. Otherwise P104 requests a whole-result check.
  Its edit replaces the entire assignment and preserves operand precedence.
- I5 infers the result of a pure, nonfailing zero-argument callback through
  library thread/join calls. Scope, capture-loan, and single-extraction rules
  remain required through stored callbacks, fields, and global captures.
- I6 preserves the runtime's real numeric, ordered, and copyable requirements
  through builtin callable aliases, generic fields, and branch joins.
  Numeric means Int/Nat/Float. Ordered also permits String/Bytes.
  `abs` widens a refined input to its base numeric result.
  Cloning APIs require copyable members.

The [checked call contract](checker-call-contracts.md) records exact checker
forms. The coverage reference maps the named checker correction regressions.
The earlier examples do not establish the new boundary assertions.
The native typed-boundary component run is not consolidated compiler acceptance.
Do not mark an unexecuted correction passed.

The corrected checker component passed 54 tests and measured 96.67% line and
95.98% region coverage without implementation exclusions. The inspected run
executes stored-callback loans, stale-policy cache rejection, and concrete-stage
payload tests as well as I1/I2/I4/I5/I6. It also verifies contextual fresh
collections and explicit String copy/transfer. This is not workspace coverage.
The collection-literal follow-up and unchanged String return rule were separate
checker gap work. Do not claim the committee reviewed that small follow-up.

N2 permits runtime fallback only for known builtin function values when no
compiled user function is selected. Unknown names remain failures.
The named builtin/effect alias regressions pass in retained backend evidence.
Committee observations additionally confirm a user override.

- Local saved acceptance covers all 49 migrated cases, three Fibonacci backends,
  finite proof gates, and the body-edit proof regression.
- Six CLI capture tests exercise real values, errors, side-effect-free replay,
  task records, recording failures, global-destructor capture, and fatal typed
  Replay configuration faults.
- Runtime and backend tests assert task overlap, cancellation, last-use loans,
  move identity, and cleanup. A later native runtime component run passed
  twenty-two groups under address, undefined-behavior, leak, and thread sanitizers.
  Its `typed_boundaries` and `task_fault_boundaries` groups check direct and child
  Replay failures. Generated ORC/native assertions also preserve fatal faults
  and catchable domain errors.
  The coverage reference links those observations. Final consolidated evidence
  is still separate.
- The WebAssembly runtime deliberately reports capability errors for filesystem,
  network, tasks, locks, recording capture, and cryptography. It has no
  native-library parity for those operations. Replay can load a recording from
  an explicitly preopened WASI directory.
- Known state-valued effects now have compiled descriptors for the exact
  machine, stage, and payload. The all-target regression accepts live and
  Replay values and rejects wrong stages or payloads. The coordinator reports
  final committee acceptance, including zero-payload Replay and invalid extra
  payloads. Unspecified stages and unresolved generic schemas remain fail-closed.
  Replay cannot reconstruct functions, tasks, or OS resources. No permissive
  untyped decoder fills these gaps.
- Persistent artifact reuse now consumes verifier code fingerprints. The
  inspected backend tests exercise actual cache hits, body and ABI identity
  changes, unchanged-caller transitive invalidation, and fresh-NodeId stability.
  This supersedes the earlier unsupported-cache boundary. ORC reuses LLVM IR,
  not native machine code. Native/wasm builds reuse objects but still link.
- Finite verification supports only its documented pure expressions and safety
  properties. Unsupported expressions and insufficient limits return incomplete.
- Standard-library APIs are documented in `docs/standard-library.md`. That
  reference states native dependencies and target capability limits.
- Full implementation coverage at or above 95% still needs consolidated
  evidence for the final snapshot. Committee closure, local case counts, and
  CLI-only coverage do not satisfy that gate.
- The integrated baseline failed the 95% gate: workspace regions were 94.91%;
  backend lines/regions were 92.54%/87.11%. These are historical values, not
  coverage measurements of the final corrected snapshot.
- Runtime native/wasm executions passed, but baseline Groundwork checks were
  inconclusive because successful compiler runs left empty required build logs.
  Later native component logs retain compiler identities, actual commands, and
  exit statuses. The matching consolidated Groundwork evidence is still needed.

## Verification rule

The manifest's initial `unverified` fields remain unchanged. It stores expected
outcomes. The coverage reference links actual source assertions and saved local
observations separately. Only an observed execution can support a verified
claim. Preserve the exact command and saved evidence. Local observations do
not certify the changing final snapshot. Documentation review and JSON
validation do not establish compiler conformance.
