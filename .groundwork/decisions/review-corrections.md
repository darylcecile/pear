# Enforce checked contracts at mutation and effect boundaries

Status: accepted; committee corrections closed. Consolidated verification
remains a separate acceptance requirement.

## Context

The first integrated committee used Opus and Grok. Each reviewer ran the
reported failures with a current CLI. Both accepted all six findings.
No material disagreement remains. The coordinator accepted these corrections.
The earlier foundation findings about ownership identity, proof gates,
canonical names and first task failure were closed.

The baseline Groundwork run is `2026-12-23T04-46-26-479Z_9ecee3e2`.
Its passing examples do not disprove the additional review reproductions.
Its workspace coverage gate failed: the backend reached 92.5367 percent
lines and 87.1082 percent regions. Other Rust crates passed both thresholds.
Two runtime checks were inconclusive because successful compiler runs left
empty required build logs. These results are not a final acceptance record.

## Decisions

1. A provider must implement the declared effect operations. Check parameter
   modes, parameter types, return types and permitted error types. A class
   name suffix is not evidence of conformance.
2. A custom effect needs an available capability at its call boundary.
   Preserve private effect inference and the default Files provider.
   A missing capability must not produce an undeclared Err as a successful
   value of another type.
3. Replay must decode results against the checked operation contract.
   Validate nested values and canonical nominal error identity before a
   caller can use the value. Unknown descriptors must fail explicitly.
   Invalid recordings must not fall back to live operations.
4. Mutable arguments must preserve the destination type. A refined value
   cannot be widened to a mutable base-type alias. Compound assignment must
   check the resulting value, not only the right operand.
5. Function-valued arguments must participate in generic inference.
   The thread and join APIs must preserve the same scope, loan and ownership
   requirements as the language task operations.
6. Builtin generic contracts must state actual numeric, ordered and copyable
   requirements. Reject unsupported values before execution rather than
   accepting a call that the runtime cannot implement.

## Replay fixture migration

Version 1 recordings use canonical error names such as `std.files.FileError`.
A valid recorded domain error remains an ordinary catchable `Err`.
A missing entry, absent provider or invalid typed recording is instead an
execution fault. Stop before user `try` or `match` handling. Do not invent a
domain error, especially for an operation that declares no errors.

The coordinator approved migration of short-name fixtures and the
catchable-miss assertion. These were choices made during this unreleased
implementation, not compatibility requirements from the user. README section
05 requires Replay to report an error and forbids a live fallback. It does not
specify the recording format or require a catchable FileError for a miss.
Preserve valid recorded FileError handling and all no-live-I/O assertions.
Historical passing fixture results remain historical.

## Consequences and verification

Some previously accepted invalid programs will receive diagnostics.
Valid proposal examples must retain their behavior.
Keep corrections in the existing checker, runtime and backend paths.
Do not add a separate interpreter or permissive fallback.

Each correction needs focused regression assertions. Keep the 95 percent
line and region gates unchanged. Record real compiler invocations in build
evidence rather than adding artificial success messages.

Both reviewers completed the bounded correction re-review. The direct
I1-I6 corrections passed their stated cases. They agreed on two remaining
integration faults:

- N1: A child context fault was converted to an undeclared ConcurrencyError.
  Propagate context faults at await and scope exit. Keep valid declared domain
  errors catchable. Preserve the first cause and deterministic cleanup.
- N2: ORC treated a valid builtin function value as an unknown compiled
  function. Permit fallback only for known runtime builtins. Keep actual
  unknown-function errors.

Both reviewers accepted the focused corrections. Fresh CLI runs show that
child Replay faults stop before user result handling, while declared domain
errors remain catchable. Opus repeated the competing first-cause case three
times. Grok accepted those results without claiming another execution.
Builtin function values now execute through ORC, and unknown functions still
fail. Concrete-stage live and Replay values work; incorrect stages and
payloads fail before user handling. Neither reviewer reported another
actionable finding.

Grok also accepted the later fresh-collection contextual typing change in a
separate bounded source review. It resolves only fresh literal member types.
It does not widen existing mutable collections or dynamic Nat values.
Out-of-range and mismatched members retain diagnostics. Returning a borrowed
String still requires an explicit copy or ownership transfer.

The coordinator closes this committee cycle. Reopen it only for a material
failure from the final verification or a subsequent implementation change.
The consolidated Groundwork run must independently establish the final
source snapshot, coverage thresholds and runtime outcomes before delivery.

## Final verification correction

Run `2026-12-23T05-54-40-878Z_c9c6626a` exposed an unstable benchmark test.
The saved median was `62.1666445`; reconstruction from JSON samples produced
`62.166644500000004`. Exact floating-point equality rejected this rounding
difference. The test now permits eight scaled machine-epsilon units for JSON
round trips and seconds-to-milliseconds conversion. It still checks sample
count, output, proof results and median correctness for odd and even counts.
The focused test passes. No benchmark or compiler behavior changed.

The coordinator stopped the remaining run instead of repeating checks against
a known failing assertion. Its failed record remains intact. This narrow test
correction does not reopen the language review cycle.
