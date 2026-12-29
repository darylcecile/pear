# Proposal coverage

## Scope of this record

[README.md](../README.md) preserves the original proposal.
[Language](language.md) explains its rules.
[Gap decisions](../.groundwork/decisions/language-gaps.md) fix omitted syntax.
This table maps every proposal feature to a concrete assertion.

The saved migrated CLI run passed all **49 manifest cases**:
27 valid programs and 22 expected failures.
The retained manifest and all entry sources match the inspected fixture snapshot.
The local driver passed five acceptance tests and thirteen CLI tests.
A corrected follow-up passed all six recording tests.
All three execution modes printed `55`.
These observations do not certify the final repository snapshot.
Use the retained consolidated report for current-source coverage and review
status.
Do not treat CLI-only coverage as whole-project coverage.

The integrated review accepted corrections I1–I6 after the original local runs.
Both reviewers reproduced and accepted the findings.
The coordinator reports that Opus and Grok closed the bounded correction review.
Both accepted N1, N2, and known-stage effects, with no new findings.
Grok accepted the later fresh-collection typing change in a separate source
review. The borrowed String rule did not change.
The retained consolidated report determines final snapshot and aggregate
coverage status.
The native typed runtime boundary has separate passing component evidence.
Earlier passing examples do not contradict those reproductions.
See [the accepted correction record](../.groundwork/decisions/review-corrections.md).

The [manifest](../examples/expected.json) contains requirements.
Its initial `unverified` fields remain unchanged.
The [struct example](../examples/structs.pr) is not part of the 49 cases in the saved run.
Observed results live separately.
The current run identity belongs to the retained verification report.

### Evidence labels

| Label | Evidence source | What it establishes |
| --- | --- | --- |
| A | `.groundwork/tmp/canonical-replay-evidence/acceptance.json` | All 49 migrated cases passed expected exit, output, diagnostic, proof, or format assertions. Each case retains source and command. Replay miss exits 4 with empty stdout. |
| X | `.groundwork/tmp/canonical-replay-evidence/backends.json` | ORC ran; native and wasm artifacts compiled and executed; each printed `55`. |
| C | `.groundwork/tmp/canonical-replay-evidence/{driver,recording-followup}.log` | The driver passed five acceptance and thirteen CLI tests. Its two obsolete recording assertions failed. The corrected follow-up passed all six recording tests. |
| R | `.groundwork/tmp/canonical-replay-evidence/{recording-read,recording-files,recording-tasks,recording-destructor,replay-boundaries}.json` | Actual canonical errors retain the same OS message after file changes/deletion. Fatal try/match misses leave live files unchanged; short labels are rejected. Task and destructor captures remain covered. |
| B | `.groundwork/tmp/benchmark-evidence/{measurements,benchmark-result}.json` | Five real samples; separate startup/execution and clean/unchanged/edit measurements; correctness and proof assertions. |
| N | `.groundwork/cache/runtime-check-31231/{report.txt,abi.log,tests.log,sanitizer.log,tsan.log}` | Twenty-two native runtime groups passed, including typed/task-fault boundaries, ASan/UBSan/LSan, and TSan. All 79 ABI declarations have implementations. C line coverage is 98.41%, with 150 of 150 functions covered. |
| M | `.groundwork/cache/runtime-metadata-12594/report.txt` | Rust runtime metadata coverage is 99.71% lines and 99.55% regions. This is one crate, not the workspace. |
| W | `.groundwork/cache/runtime-wasm-31230/{build.log,tests.log,runtime.wasm}` | Real wasm arithmetic, typed success/rejection, and explicit unavailable-OS capability checks passed. The build log retains compiler/linker commands and exit statuses. |
| E | `.groundwork/backend-tools/final/backend-tests.log` | The inspected targeted backend suite passes. It lists the cache hit/invalidation tests and the module-level fresh-NodeId test as executed tests. This is not a full-workspace coverage result. |
| T | `.groundwork/backend-tools/final/typed-boundary-tests.log` | Four typed Replay tests passed through ORC and native output. Seven feature tests passed, including real thread/join execution with functions, closures, and linear results. Eleven unit tests also passed. |
| H | `.groundwork/cache/checker-coverage/{cargo.jsonl,report.txt,coverage.json}` | All 54 checker tests passed. Checker coverage is 96.67% lines and 95.98% regions, with no implementation exclusions. This is one crate, not aggregate acceptance. |
| J | `.groundwork/tmp/task-replay-evidence/{test.log,task-replay-boundaries.json}` | `spawned_replay_faults_preserve_the_task_error_boundary` passed four scenarios through ORC/native: Files miss, custom miss, implicit-join miss, and a catchable canonical domain error. Live files remain unchanged. |
| U | `.groundwork/backend-tools/final/builtin-alias-tests.log` | Builtin function aliases and default/named function values pass. Effect function values retain provider dispatch and reject wrong Replay result types. |
| V | Coordinator's final Opus/Grok closure handoff | Both accepted N1, N2, and known-stage effects. Fresh CLI observations cover fatal child faults, catchable domain errors, repeated first-cause checks, builtin aliases, a user override, and valid/invalid concrete stages. This is a reported review result, not an aggregate test run. |
| F | Retained consolidated Groundwork report | Final snapshot, full coverage, sanitizer results, committee resolution, and remaining delivery gates. Consult that report; this document does not claim its result. |

These local evidence files are not installed with Pear.
The test sources below are the durable reproduction paths.
Earlier failed attempts remain in the evidence directory.
They are not the passing observations summarized above.
The earlier pre-migration records remain in `.groundwork/tmp/cli-coverage`.
They are historical and are not the migrated acceptance result.

### Test source labels

| Label | Source and assertion scope |
| --- | --- |
| `acceptance` | [CLI acceptance tests](../crates/pear-cli/tests/acceptance.rs). `every_manifest_case_has_observed_cli_results` checks exact manifest expectations. `check_diagnostics` maps categories to actual codes. `check_proof` checks counts and witnesses. |
| `cli` | [CLI tests](../crates/pear-cli/tests/cli.rs). Source selection, formatting, diagnostics, backend isolation, and benchmark failure handling. |
| `recording` | [Capture tests](../crates/pear-cli/tests/recording.rs). Live data, filesystem side effects, concurrent records, save failures, and global destructors. |
| `checker` | [Semantic tests](../crates/pear-checker/tests/checker.rs). Types, names, ownership, effects, refinements, and states. |
| `parser` | [Syntax tests](../crates/pear-parser/tests/syntax.rs). Grammar, source ranges, comments, and format round trips. |
| `backend` | [Execution tests](../crates/pear-backend/tests/execution.rs). Real generated code, lazy ORC functions, native/wasm output, cleanup, and common gates. |
| `artifacts` | [Artifact cache tests](../crates/pear-backend/tests/support/cache.rs) and [cache implementation](../crates/pear-backend/src/cache.rs). Real compiler bypass on a hit, body/ABI identity misses, and transitive caller invalidation. |
| `ownership` | [Backend ownership tests](../crates/pear-backend/tests/ownership.rs). Constructor transfers, result extraction, task outcomes, and destructor-bearing loans. |
| `replay-boundary` | [Typed Replay tests](../crates/pear-backend/tests/replay_boundary.rs). Checked scalar/container/object decoding, canonical errors, nested rejection, refinements, and destructor identity through ORC and native output. |
| `runtime` | [Native runtime tests](../runtime/tests/runtime_test.c). Memory, data, libraries, real task overlap, cancellation, and recording. |
| `models` | [Finite model tests](../crates/pear-verifier/tests/models.rs). Exhaustive counts, witnesses, limits, unsupported expressions, and vacuity. |
| `cache` | [Cache tests](../crates/pear-verifier/tests/cache.rs) and [real checker pipeline](../crates/pear-verifier/tests/pipeline.rs). Reuse, invalidation, imported bodies, and cache identity. |
| `gates` | [Proof gates](../crates/pear-verifier/tests/gates.rs) and [core gates](../crates/pear-core/tests/foundation.rs). Every required model needs a matching canonical proof. |

**Observed** means that the named saved local execution checks the stated
assertion.
**Source test** means that the cited test defines the assertion; its final
execution result belongs to F.
**Committee** identifies the coordinator-reported review observations in V.
**Limited** names an implementation boundary or incomplete requirement.

## Accepted integrated-review corrections

This table distinguishes component observations from pending integrated checks.
Retain the original assertions and coverage thresholds.

| ID | Required correction | Verification scope | Current status |
| --- | --- | --- | --- |
| I1 | Providers structurally implement the declared operations. | Checker `provider_operations_follow_canonical_contracts_not_names`: invariant modes/parameters, compatible results, error subsets, and universally valid generic operations. | Observed H. |
| I2 | A custom effect has an available capability at its call boundary. | Checker `root_effect_capabilities_are_lexical_and_transitive`: private inference, lexical providers, transitive requirements, and the default Files provider. Recording `replay_configuration_faults_are_fatal_without_live_fallback`. | Observed H/R/C. The CLI rejects a statically missing provider with P301 before execution. |
| I3 | Replay decodes against the checked result/error contract. | Runtime `typed_boundaries`; replay-boundary `files_replay_rejects_wrong_success_and_canonical_error_before_match`, `custom_effect_replay_decodes_declared_scalar_container_and_generic_types`, `custom_errors_refinements_and_destructors_keep_declared_identity`, `custom_replay_rejects_nested_type_and_nominal_field_mismatches`; recording `replay_configuration_faults_are_fatal_without_live_fallback`. | Observed N/W for the typed runtime, T for ORC/native boundaries, and A/R/C for canonical-only CLI migration and fatal misses. Final integrated evidence remains pending. |
| I4 | Mutable arguments and compound assignment preserve the destination type. | Checker `refined_mutable_places_and_compound_results_preserve_invariants`: exact mutable place types, nested containers, complete-result proofs, and permission-sensitive P104 edits. | Observed H. Proof uses identity updates or at most 4096 bounded integer candidates. The edit replaces the full assignment and preserves operand precedence. |
| I5 | Function-valued arguments infer thread results and preserve task lifetime rules. | Checker `higher_order_thread_inference_and_lifetimes`, `first_class_builtin_contracts_survive_aliases_fields_and_branches`, and `thread_capture_contracts_survive_callable_storage`; backend feature `thread_and_join_run_functions_closures_and_linear_results`. | Observed H/T for pure nonfailing callbacks, scopes, stored/global capture loans, single extraction, and generated execution. |
| I6 | Builtin generics retain real numeric, ordered, and copyable constraints. | Checker `builtin_bounds_reject_unsupported_values_and_linear_clones`, `first_class_builtin_contracts_survive_aliases_fields_and_branches`, and `stale_call_contract_policy_cannot_authorize_reuse`; runtime `builtin_bounds` metadata. | Observed H. Numeric means Int/Nat/Float; Ordered also permits String/Bytes. Cloning APIs require copyable members. Stale checker policy cannot authorize cached checks. |

The measured integrated baseline reached **96.89% lines and 94.91% regions**
across the Rust workspace.
The backend reached **92.54% lines and 87.11% regions**.
The backend and workspace region gates therefore failed the 95% requirement.
The other Rust crates passed both thresholds in that baseline.
These are historical measurements, not coverage of the corrections.

Native and wasm runtime tests executed successfully in the baseline.
Groundwork marked their checks **inconclusive** because successful compiler
commands produced empty required build logs.
Later N/W component logs retain real compiler identities, commands, and exit
statuses. The coordinator still owns the consolidated evidence check.
An empty log is not a passed evidence check, and artificial success text is not
a replacement for the compiler invocation.

The coordinator approved an explicit I3 recording migration.
Version 1 nominal errors use canonical names, including `std.files.FileError`.
Short labels are rejected; no Files-only compatibility path remains.
A valid recorded domain error is catchable.
A missing entry, absent provider, or malformed typed value stops execution
before user result handling.
The CLI owner migrated the original short-label and catchable-miss
expectations. A/R/C retain the passing corrected observations.
All 49 cases and the no-live-fallback assertions remain.
The pre-migration observations do not verify the changed expectations.

### Child task fault boundary

The N1 correction keeps runtime faults separate from typed domain errors.
Runtime `task_fault_boundaries` checks both await ownership modes and implicit
joins, wrong recorded values, unchanged domain-error identity, cancellation
ordering, missing task results, and failure-retention allocation errors.
Observed N/J confirms that a child Replay fault cannot become a catchable
`ConcurrencyError`.
A genuine runtime fault stays fatal even after an earlier domain failure.
Cooperative cancellation alone does not replace that domain error.
Committee V accepts N1. Consolidated snapshot acceptance remains separate.

### Builtin function values and known stages

The N2 correction lets known runtime builtin values use their runtime operation
when ORC has no compiled user function for that name.
It does not accept an arbitrary name merely because it starts with `std`.
Backend `builtin_function_values_fall_back_without_poisoning_the_jit_context`
prints 7 and -2.
`effect_function_values_keep_provider_dispatch_and_typed_replay_boundaries`
retains typed effect handling through function aliases.
Observed U passes these regressions.
The resolver test `lazy_resolver_contains_failures_at_the_c_boundary`
retains actual unknown-function errors.

Committee V accepts N2 and known-stage effects.
Opus observed a valid zero-payload Ready recording and rejection of an extra
payload. Grok independently observed a valid live stage, builtin results, and
a user override.
Opus also observed fatal spawned misses and wrong success values before result
arms, valid FileError/ReadError handling, and three successful first-domain-cause
repetitions.
The collection-literal follow-up and unchanged String ownership rule rely on H,
not on this committee closure.

## Language and compiler requirements

| Proposal | Required behavior | Exact case or test | Evidence and boundary |
| --- | --- | --- | --- |
| 01 | A one-call script executes. | Manifest `hello` | Observed A. |
| 01 | Functions have typed parameters, explicit returns, and implicit results. | `fibonacci`, `ownership`, `format`; backend `control_flow_recursion_implicit_returns_and_short_circuit` | Observed A for fixtures; source test covers further return paths. |
| 01 | Braces define blocks; indentation does not. | `format`, `scopes`; parser `control_flow_assignment_and_tasks` | Observed A; source grammar assertion. |
| 01 | Nat is nonnegative; arithmetic does not silently wrap. | `nat-negative`, `values`; backend `checked_integer_overflow_is_an_execution_failure`; runtime `arithmetic` | Observed A for rejection and zero repeat; overflow source tests. |
| 01 | Tuple assignment reads all old values first. | `values`, `fibonacci` | Observed A. |
| 01 | Let prevents reassignment; var permits it. | `let-assignment`, `values` | Observed A. |
| 01 | Fresh collection members use their expected types without retyping existing storage. | Checker `fresh_collection_literals_use_their_expected_member_types` | Observed H for nested List/Set/Map/Tuple literals, mixed signed literals, refined members, and member NodeId types. Existing List[Nat] storage and dynamic Nat values cannot widen to Int. |
| 01 | Block and function scopes contain local names. | `scopes`, `scope-name`; checker `lexical_bindings_tuple_updates_and_control_flow` | Observed A; source test. |
| 02 | Module namespaces remain separate. | `module-namespaces`, `module-alias`, `module-named` | Observed A. |
| 02 | Exported names are public; other names are private. | `module-private`; checker `module_privacy_named_aliases_and_dependencies` | Observed A and source assertions. |
| 02 | Alias and named imports resolve. | `module-alias`, `module-named`, `effects` | Observed A. |
| 03 | Classes have constructor fields and statically selected methods. | `prototypes`; backend `classes_methods_frozen_prototypes_and_independent_copies`; checker `preserves_original_ast_ids_and_canonical_calls` | Observed A for behavior. Checked-symbol assertions support static selection; output alone does not prove dispatch method. |
| 03 | Constructors and destructors are optional. | `prototypes`, `ownership`; parser `declarations_preserve_the_shared_contract` | Observed A and source grammar assertions. |
| 03 | Destructors run once and cleanup follows ownership. | `destruction`; ownership `constructor_takes_keep_one_owner`; backend `destructors_run_once_for_aliases_and_early_returns` | Observed A for the fixture; source tests for transfer and early return. |
| 03 | A prototype fixes nested fields. | `prototype-write`; checker `frozen_nested_fields_and_disjoint_copies` | Observed A; source assertions. |
| 03 | With creates an independent object of the same class. | `prototypes`, `prototype-nested`; runtime `move_identity` | Observed A. Resource fields without an independent copy are rejected. |
| 03 | Type prototypes provide String methods through self. | `strings`; parser `declarations_preserve_the_shared_contract` | Observed A; source grammar assertion. |
| 03 | Replacement changes only the first literal match and leaves self unchanged. | `strings` | Observed A, including no match and empty search. |
| 04 | Ref and omitted permission are read-only borrows. | `ownership`, `read-borrows`; checker `borrow_last_use_aliases_and_read_only_fields` | Observed A; source tests reject writes through a read alias. |
| 04 | Multiple readers can coexist; mut excludes conflicting access. | `read-borrows`, `borrow-overlap`; checker `call_aliases_and_nested_argument_evaluation`, `refined_mutable_places_and_compound_results_preserve_invariants` | Observed A/H for alias conflicts and I4 destination-type preservation. |
| 04 | Take transfers the original owner without copying it. | `use-after-take`, `destruction`; runtime `move_identity`; ownership `constructor_takes_keep_one_owner` | Observed A and N. Runtime assertions check original pointer identity and one destructor. |
| 04 | Returning a borrowed String requires an explicit copy or owner transfer. | Checker `explicit_string_copy_or_transfer_can_return_owned_text` | Observed H: `s + ""` and a `take` parameter are accepted; a bare borrowed return is rejected with P203. String copyability does not authorize silent deep-copy returns. |
| 04 | Borrows end at last use and cannot outlive owners. | Checker `borrow_last_use_aliases_and_read_only_fields`, `references_cannot_escape_or_take_the_owner`, `task_result_moves_and_borrow_owner_lifetimes_are_enforced`; ownership `ref_task_and_closure_captures_loan_linear_owners` | Source rejection tests; E executes destructor-bearing task and closure loans. F supplies final snapshot evidence. |
| 04 | All return, error, cancellation, and block exits clean owners. | Backend `destructors_run_once_for_aliases_and_early_returns`; ownership `try_moves_original_destructor_payload`; runtime `move_identity`, `allocation_cleanup`, `concurrency` | Observed N/E for runtime paths, sanitizers, and generated exits. The simple manifest is not a complete cleanup proof. |
| 04 | Source has no raw pointers or unsafe escape; target has no tracing collector. | [Runtime ownership contract](standard-library.md#ownership-and-platform-limits); runtime `move_identity`; parser `malformed_syntax_produces_diagnostics` | Architecture/source review plus memory checks. Internal resource reference counts are disclosed, not hidden. |
| 05 | Effects are explicit bodyless operation interfaces, not modules. | `effect-interface`, `module-not-effect`; parser `declarations_preserve_the_shared_contract` | Observed A and source grammar assertions. |
| 05 | Import, uses, and provide have separate roles. | `effects`, `effect-contract`, `module-not-effect` | Observed A. |
| 05 | Private effect and error contracts are inferred transitively. | `effects-error`; checker `effect_inference_is_transitive_and_exported_contracts_are_checked` | Observed A for the fixture; source test checks transitive canonical lists. |
| 05 | Exported effect and error contracts are complete. | `effects`, `effect-contract`, `try-permission`; checker `exported_constructors_and_methods_obey_effect_contracts` | Observed A; source tests cover constructors and methods too. |
| 05 | Fails, Ok, Err, and try preserve typed results. | `typed-errors`, `refinement-try`; backend `errors_propagate_without_double_wrapping_success` | Observed A; source test rejects double wrapping. |
| 05 | Results preserve owned payloads. | Ownership `try_moves_original_destructor_payload`, `match_and_task_outcomes_keep_original_identity`; checker `linear_results_are_moved_once_and_explicit_copies_are_distinct` | Observed E for generated ownership paths; source rejection tests. Noncopyable extraction consumes the source once. |
| 05 | Providers apply through calls and restore after scope exit. | `effects`, `tasks`; backend `effects_try_and_provider_restore_use_real_recorded_values`; checker I1/I2 tests above | Observed A for dynamic calls and H for structural conformance and custom capabilities; source test for restoration. |
| 05 | Replay supplies recorded success and typed errors. | `effects`, `effects-error`; recording `live_values_and_real_file_errors_survive_changes_and_deletion`; runtime `typed_boundaries`; `replay-boundary` | Observed A/R/C for canonical recorded values and the unchanged actual OS message. N/W/T verify typed component boundaries. Final integrated acceptance remains separate. |
| 05 | Replay misses never fall back to real I/O. | `replay-missing`; runtime `filesystem_replay`, `capture_replay`; recording `every_files_operation_replays_without_repeating_side_effects`, `replay_configuration_faults_are_fatal_without_live_fallback` | Observed A/R/C/N. Both try and match misses exit 4 before user output and leave the existing live file unchanged. Exhausted entries also fail without fallback. |
| 05 | Recordings have an explicit format and capture path. | Recording tests `live_values_and_real_file_errors_survive_changes_and_deletion`, `recording_open_and_save_failures_return_nonzero`, `effects_in_global_destructors_are_saved_before_finalization` | Observed R/C. `--record` performs live I/O; opaque resources are not fabricated. |
| 06 | Spawn starts concurrent tasks; await obtains results. | `tasks`; runtime `concurrency` | Observed A/N. The native runtime execution passed the peak-active-task assertion of at least two. |
| 06 | Every scope exit joins children, including unawaited tasks. | `task-join`; runtime `concurrency`, `move_identity`; backend `tasks_materialize_functions_and_join_before_scope_exit` | Observed A/N for implicit join, runtime failure, and context teardown. Generated-path assertions remain mapped to backend tests. |
| 06 | Tasks inherit providers. | `tasks`; recording `concurrent_effect_calls_have_complete_records` | Observed A, R, C. |
| 06 | Failure cancels siblings and preserves domain-error identity until all tasks join. | `task-failure`; runtime `concurrency`, `move_identity`, `task_fault_boundaries`; [backend scope test](../crates/pear-backend/tests/scope_failure.rs) `a_body_error_cancels_and_joins_a_running_sibling` | Observed A/N/E/J for script failure, task/body failure, cancellation acknowledgement, and error identity. A canceled sibling does not replace the first domain error. Genuine runtime faults remain fatal. |
| 06 | Child runtime faults do not become fabricated typed errors. | Runtime `task_fault_boundaries`; recording `spawned_replay_faults_preserve_the_task_error_boundary` | Observed N/J for explicit await and implicit join. Fatal Files/custom misses produce no user output; a valid custom domain error remains catchable and prints its real code 42. |
| 06 | Parent/task and task/task conflicting writes are rejected. | `task-overlap`; checker `task_conflicts_await_and_disjoint_fields`, `global_and_closure_captures_participate_in_task_race_checks` | Observed A and source assertions. |
| 06 | Tasks cannot detach or leave owners behind. | `spawn-without-scope`; checker `task_result_moves_and_borrow_owner_lifetimes_are_enforced`; ownership `ref_task_and_closure_captures_loan_linear_owners` | Observed A for scope requirement; source tests for loans. Noncopyable outcomes can be awaited only once. |
| 07 | Bounds are inclusive; known violations fail compilation. | `refinements`, `score-literal`; checker `refinement_proofs_ranges_and_permission_sensitive_edits` | Observed A and source assertions. |
| 07 | Runtime checking handles valid and invalid input. | `refinements`, `refinement-try` | Observed A. |
| 07 | Result matches handle both variants and contain payload scope. | `match-incomplete`, `typed-errors`; checker `results_match_all_outcomes_and_arm_scope` | Observed A and source assertions. |
| 07 | Checks can be omitted only with a proof of the refinement. | Checker `constant_refinement_solver_checks_arithmetic_and_boolean_predicates`; backend `refinements_results_and_typestate_guards` | Source tests distinguish statically valid values from explicit runtime checking. No general check-elimination optimizer is claimed. |
| 08 | Construction, event parameters, target stages, and guards work. | `quiz-pass`; checker `typestate_guarded_error_payload_retains_exact_stage` | Observed A; source test checks the exact next-stage and refusal types. |
| 08 | Invalid events on known stages fail compilation. | `state-event` | Observed A. |
| 08 | Concrete stage annotations retain resolved payload types. | Checker `concrete_stage_effect_signatures_publish_resolved_payloads`; replay-boundary `known_typestate_effects_validate_stage_and_payload_in_all_targets` | Observed H for `Machine.Stage`, resolved payloads, and invalid stage annotations/providers. The backend source test covers live/Replay success and stage/payload rejection through ORC, native, and WASI. Committee V confirms known-stage behavior, including empty-payload stages. |
| 08 | A refused guard returns the unchanged owned stage. | `quiz-refused`; backend `refinements_results_and_typestate_guards` | Observed A: a second Continue remains refused. Source ownership tests cover move identity. |
| 09 | All 101 scores yield exactly 123 guarded reachable states. | `model-guarded`; models `quiz_exhausts_all_scores_and_preserves_witnesses` | Observed A: 1 Answering, 101 Scored, 21 Completed. |
| 09 | Removing the guard produces a real violating path. | `model-unguarded` | Observed A; acceptance checks the path and a score from 0 through 79, not an invented fixed score. |
| 09 | The property threshold is independent of passed. | `model-threshold`; acceptance `one_line_body_edit_repeats_the_dependent_proof` | Observed A/C/B: Completed(79) violates the unchanged property. |
| 09 | A vacuous property reports unreachable completion separately. | `model-unreachable`; cli `proof_messages_include_status_trace_and_vacuity` | Observed A/C: 102 states, zero Completed. This is not a progress guarantee. |
| 09 | Limits or unsupported domains produce incomplete. | `model-unbounded`; acceptance `proof_failures_block_every_backend_before_output_is_created`; models `exhaustive_search_distinguishes_limits_unknowns_and_semantic_errors` | Observed A/C, including CLI limit 2. Unsupported proof expressions remain explicitly limited. |
| 10 | Text and JSON use the same diagnostic, location, and edit. | `score-input`, `score-input-try`; acceptance `every_manifest_case_has_observed_cli_results` | Observed A/C: P104, identical locations, edits, and review fields. |
| 10 | Locations are one-based; range ends are exclusive. | `score-input`, `score-input-try`; parser `unicode_ranges_use_code_points_and_exclusive_ends`; core `one_diagnostic_drives_the_readme_text_and_json_edit` | Observed A for exact fixture ranges; source tests cover Unicode. |
| 10 | Try edits need error permission; other callers get match. | `score-input`, `score-input-try` | Observed A/C. Permission uses canonical `std.data.RefinementError`. |
| 10 | Edits that add error handling require review. | `score-input`, `score-input-try` | Observed A: `review` is true. |
| 11 | All execution modes accept the same checked program and gates. | Backend `same_semantic_and_proof_gate_precedes_tool_discovery`; acceptance `proof_failures_block_every_backend_before_output_is_created`; `gates` | Observed C for CLI gates; source tests check direct backend and missing-proof cases. |
| 11 | Run uses real LLVM ORC and compiles functions on demand. | Backend `fibonacci_uses_native_code_in_all_three_modes`; [ORC implementation](../crates/pear-backend/src/jit.rs) | Observed X/E. The executed backend assertion keeps the unused function absent from materialized functions. Cached LLVM IR is distinct from persistent native JIT code. |
| 11 | Builtin function values use runtime dispatch without hiding unknown functions. | Backend `builtin_function_values_fall_back_without_poisoning_the_jit_context`, `effect_function_values_keep_provider_dispatch_and_typed_replay_boundaries`; resolver `lazy_resolver_contains_failures_at_the_c_boundary` | Observed U for builtin/effect aliases and typed rejection. Source assertions preserve unknown-function errors. Committee V confirms builtin values and a user override. |
| 11 | Native compilation emits an executable; wasm uses wasm-ld and a real console host. | Acceptance `all_execution_modes_print_55`; backend `fibonacci_uses_native_code_in_all_three_modes` | Observed X/C. Native and WASI execution both return zero and print 55. Wasm library capabilities remain limited. |
| 11 | Every Fibonacci backend prints 55. | `fibonacci`; acceptance `all_execution_modes_print_55` | Observed A/X/C. |
| 11 | Startup and generated execution timings are separate. | Cli `benchmark_tool_measures_real_execution_and_preserves_failed_observations`; [benchmark harness](../benchmarks/harness.rs) | Observed B/C. Generated execution includes first-use JIT compilation and cleanup. |
| 12 | Body edits invalidate proofs while compatible caller type checks can be reused. | Acceptance `one_line_body_edit_repeats_the_dependent_proof`; cache `real_checker_skips_unchanged_caller_but_proof_rechecks_changed_callee` | Observed C/B; source tests check actual checker/proof reuse. |
| 12 | Dependencies cover checks, proofs, and compiled functions. | Cache `proof_results_persist_and_body_edits_invalidate_transitive_proofs_not_signatures`; artifacts `cache_hits_skip_clang_and_body_or_abi_changes_compile_again`, `transitive_body_edits_invalidate_an_unchanged_caller_object`; backend `persistent_function_artifacts_reuse_fresh_checked_trees`; acceptance `proof_preserving_body_edit_runs_rekeyed_cached_functions` | Observed E/C for actual artifact reuse, body/ABI identity invalidation, transitive caller invalidation, stable fresh NodeIds, and changed executed output. ORC caches LLVM IR; native/wasm cache objects. Final linking and per-engine ORC materialization still occur. |
| 12 | Check skips code generation. | Cli `check_does_not_discover_or_invoke_backend_tools` | Observed C. The test makes backend tools unusable and still completes checking. |
| 12 | Lint reports unused imports. | `lint-unused`; [lint scope tests](../crates/pear-verifier/tests/lint.rs) | Observed A: P601 warning, exit zero. Source tests cover aliases, named imports, and shadowing. |
| 12 | Fmt uses two spaces and preserves comments and meaning. | `format`; parser `canonical_format_keeps_comments_strings_and_two_space_blocks` | Observed A/C: exact format, second-pass idempotence, and executed result 7. |
| 12 | Required failed or incomplete proofs block all modes. | Acceptance `proof_failures_block_every_backend_before_output_is_created`; `gates` | Observed C for violation, unbounded input, and limit 2 across check/run/native/wasm. No artifact or execution is produced. |
| 12 | JSON distinguishes violation and incomplete. | `model-unguarded`, `model-unbounded` | Observed A. |
| 12 | Clean and one-line-edit checks have separate measurements. | Acceptance edit test; benchmark harness | Observed B: five samples each. An edit can be slower than a clean check; no speedup claim is made. |

## Additional requested outcomes

### Source-library revision

The public library now lives in [Pear source modules](standard-library.md#read-the-source).
The earlier builtin observations below describe the previous architecture.
They do not establish that the new Pear wrapper bodies execute.

The new source-layer checks are:

| Requirement | Check | Evidence file |
| --- | --- | --- |
| All seven public libraries execute from compiled Pear bodies. | Backend `all_seven_source_libraries_execute_with_native_resources_and_function_values` | `stdlib-native.json` |
| WASI executes wrappers and reports unavailable capabilities. | Backend `wasi_executes_source_wrappers_and_reports_capability_errors` | `stdlib-wasi.json` |
| Module and String body edits change cached execution on all three targets. | Backend `checked_standard_body_edits_change_cached_execution_and_caller_fingerprints` | `stdlib-body-cache.json` |
| Prototype queries use checked canonical targets. | Verifier `prototype_cache_queries_follow_the_checked_target_and_its_callers` | Verifier test log |
| The installed CLI loads bundled sources outside the checkout working directory. | CLI `copied_cli_loads_packaged_standard_sources_outside_the_checkout_cwd` | `packaged-stdlib.json` |
| Beginner value methods preserve receivers and check conversions and boundary cases. | Backend `beginner_prototypes_preserve_values_and_check_conversions_in_all_targets` | `beginner-prototypes.json` |
| DateTime factories and prototypes support bounded UTC value manipulation. | Backend `datetime::utc_datetime_values_execute_in_all_targets` | `datetime-values.json` |

These are executable assertions, not a replacement for the matching Groundwork
run. The source-layer test retains module sources and ORC materialized names.
Its filesystem and network fixtures stay local.
The Crypto case checks OpenSSL output compatibility only.
The native record inventories every public function, method, and constructor
body. It lists actual executed entries and any missing entries.
This accounting does not measure Pear source lines or branches.

| Requirement | Durable test or implementation reference | Evidence boundary |
| --- | --- | --- |
| Rust compiler | [Cargo workspace](../Cargo.toml), parser/checker/verifier/backend crates | Implemented in Rust. Runtime target code is C. This is not a Python compiler or source interpreter. Final build status is in F. |
| Filesystem library | Runtime `filesystem_replay`, `capture_replay`; recording tests | Observed R/C/N for actual Files operations, native errors, and bounds. Wasm returns capability errors, checked by W. |
| Maths library | Runtime `arithmetic`, `strings_data_math` | Observed N for overflow, domains, and numeric operations. W checks real wasm arithmetic. |
| Net library | Runtime `network` | Observed N with loopback HTTP/TCP fixtures and failure checks. Native only; wasm returns capability errors. |
| Data library | Runtime `containers`, `strings_data_math`, `move_identity` | Observed N for sorting, iterators, maps, sets, lists, empty values, and ownership. |
| Temporal library | Runtime `temporal_crypto`, `concurrency` | Observed N for time conversion, invalid dates, waits, and cooperative cancellation. Host clocks remain required. |
| Concurrency library | Runtime `concurrency`, `shared_read_loan`, `move_identity`; checker I5 tests | Observed N/H/T for runtime threads, locks, overlap, compiler loans/inference, joining, and cancellation. Wasm returns capability errors. Locks do not prevent user-created lock-order deadlocks. |
| Crypto library | Runtime `temporal_crypto`; [library reference](standard-library.md#crypto) | Observed N for OpenSSL known vectors and error assertions. No custom crypto. Wasm returns capability errors. |
| At least 95% coverage | [Coverage driver](../.groundwork/scripts/check-coverage.sh), [runtime driver](../.groundwork/scripts/check-runtime.sh) | Integrated baseline failed: workspace regions 94.91%; backend 92.54% lines and 87.11% regions. Correction coverage and final gate remain pending F. |
| TLA+ models | [Formal guide](../.groundwork/guides/formal-models.md), [TLA+ sources](../verification/tla) | Independent abstractions, not proof of compiler/runtime correspondence. Retained formal and final runs own the result. |
| Documentation and examples | [Language](language.md), [Tools](tools.md), [Standard library](standard-library.md), manifest acceptance | All twelve sections and library categories have references. Observed A covers all 49 cases after the explicit canonical Replay migration. |
| Simplified Technical English | This reference set | Short direct sentences and consistent vocabulary. No certified ASD-STE100 compliance claim. |
| Benchmarks | [Method](../benchmarks/README.md), CLI benchmark tests | Observed B/C. Separate boundaries and five raw samples are retained. No machine-independent performance claim. |
| Multi-family review | Coordinator's Opus/Grok closure; accepted correction record | Committee V closes N1/N2 and known-stage effects with no new findings. It does not review the separate literal-context follow-up. Final snapshot and coverage acceptance still belong to F. |
| Groundwork evidence and delivery | [Workflow](../.groundwork/VERIFY.md) | The coordinator owns the consolidated run and authorized delivery. Local observations do not authorize a push or PR. |

## Remaining boundaries

- Corrections I1–I6 require consolidated verification. Typed runtime, backend,
  migrated CLI, and corrected checker component checks pass.
- The baseline whole-workspace coverage gate failed. Component passes do not
  remove that failure.
- The rows above describe the earlier C lowering and `spawn` tasks. Pear now
  builds LLVM IR directly and adds [`async`](async.md) to the original
  proposal. No evidence in this record covers those changes. See the
  [decision](../.groundwork/decisions/direct-llvm-async.md).
- ORC artifact reuse saves LLVM bitcode, not persistent native JIT machine code.
  Native and wasm object reuse still requires a final link.
- WebAssembly does not provide native filesystem, network, `spawn`, thread,
  recording capture, or cryptographic capabilities in this runtime. `async`
  tasks share one worker. Locks work. Replay can load saved
  data from an explicitly preopened WASI directory.
- Known state-valued effects have checked descriptors, all-target regression
  assertions, and committee acceptance. Unspecified stages and unresolved
  generic schemas remain fail-closed. Replay cannot reconstruct functions,
  tasks, or OS resources.
- [`std.ui`](ui.md) and `view` are additions to the original proposal.
  No evidence in this record covers them.
- Model checking proves supported finite safety properties only.
  Unsupported expressions and limits return `incomplete`.
- Script arguments have no language binding; the backend rejects supplied
  arguments.
- Cancellation is cooperative. A blocking host call can delay completion.
- The native leak check uses one named suppression for a host libp11-kit
  startup allocation. It does not suppress Pear allocations.
- Committee closure does not replace final whole-project coverage and matching
  snapshot evidence. Consolidated verification and delivery status must come
  from the retained final report.

## Reproduce the mapped checks

Use the toolchain setup in [Getting started](getting-started.md) and
[LLVM backends](backends.md).

```sh
cargo test -p pear-cli --test acceptance --test cli --test recording
cargo test -p pear-checker -p pear-parser -p pear-verifier -p pear-backend
bash .groundwork/scripts/check-runtime.sh
bash .groundwork/scripts/check-benchmarks.sh
```

These are reproduction commands, not claims that this documentation edit ran
them again.
Inspect the retained observations before updating an acceptance claim.
