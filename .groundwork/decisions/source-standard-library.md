# Compile the public standard library from Pear

## Status

Accepted implementation contract for the source-library clarification.
The [annotation decision](annotations.md) supersedes only the private import syntax below.

## Reason

The public library must teach module, function, effect, and prototype patterns.
Readable files are not enough if runtime dispatch bypasses their bodies.

## Decision

- Keep public modules in `stdlib/std/*.pr` and primitive prototypes and DateTime in `stdlib/prelude.pr`.
- Embed those files in the compiler distribution and parse them as ordinary module units.
- Use typed reserved `pear.runtime.*` imports only from trusted bundled sources.
- Keep String storage and OS resources native.
- Compile public direct calls and function values through their Pear definitions.
- Map internal primitive identifiers to the existing native ABI operation names.
- Give first-class internal primitives separate compiled dispatch functions.
- Keep Files provider and Replay dispatch at the effect boundary inside the Pear wrappers.
- Keep declared generic, ownership, failure, and task contracts on public callable types.
- Include public bodies and canonical prototype targets in cache dependency queries.
- Do not create executable initializers for declaration-only modules.

## Checker and representation contract

`pear_runtime::standard_sources()` embeds public source. The checker loads
reachable standard imports and the implicit prelude for filesystem callers and
direct `check` callers. Stable source paths start with `stdlib/`. Search-path
files cannot override these modules. Primitive permission requires the exact
bundled source unit, not just a reserved module name or source path. Import
permission is checked for each importing module, before dependency deduplication.

Public errors are Pear classes with a `message: String` field. Source aliases
preserve the existing canonical socket, iterator, and lock resource identities.
`Callback[T]` aliases the existing pure zero-argument function type. No parser
syntax or C ABI extension is required.

Primitive numeric, ordered, and copyable requirements infer serializable
contracts for each wrapper's own generic variables. Collection membership
retains collection and key constraints. These contracts survive renamed generic
wrappers and callable aliases. An unconstrained type variable is not a wildcard
return type: a body cannot return an unrelated generic or concrete value as T.

Only a whole-body, parameter-for-parameter delegate inherits the task primitive's
lifecycle contract. Other functions cannot return local task handles. The
checker removes stale callable declarations when dependencies disappear, even
when other checked bodies are reused.

`data.range` names its first parameter `begin`. The old native label `start` was
reserved by the parser and could not appear in a named call. Positional behavior
is unchanged.

## Consequences

Installed tools need no checkout-local standard-library directory.
The public API remains stable while internal native operations remain an implementation detail.
A library body edit requires compilation and invalidates dependent artifacts.
Runtime-only tests cannot prove the public source layer works.
Backend tests must observe compiled wrapper names, body-sensitive execution, and target limits.

## Verification

See the [backend guide](../guides/backends.md), [CLI guide](../guides/cli.md),
and [standard-library reference](../../docs/standard-library.md#verification).
The coordinator retains the matching consolidated Groundwork run.

The [checker guide](../guides/checker.md) and
[source guide](../../stdlib/README.md) describe the source loader and inferred
contracts. Checker tests cover embedded resolution, primitive privacy, generic
requirements, task forwarding, and removal of cached standard declarations.
Runtime metadata tests cover the embedded modules and native boundary. Coverage
thresholds remain at least 95 percent Rust lines and regions per crate and
workspace, and 95 percent C lines.

## Approved beginner prelude extension

The user approved a focused core set on 2026-12-23. Keep predicates, min/max,
clamp, Boolean logic, Boolean conversions, and strict Boolean parsing in Pear.
Native helpers handle UTF-8 representation operations and checked integer
formatting/parsing. No C ABI declaration or new language syntax is required.

- Int and Nat predicates are total at their numeric extremes. `min`, `max`,
  and `clamp` do not perform overflow-prone arithmetic. Reversed clamp bounds
  return canonical `std.maths.MathError`.
- Int-to-Nat rejects negatives. Nat-to-Int rejects values above `INT64_MAX`.
  String-to-Int accepts an optional ASCII `+` or `-` and decimal digits.
  String-to-Nat accepts decimal digits only. Leading zeros are allowed.
  Empty input, whitespace, separators, fractions, non-ASCII digits, and range
  overflow return canonical `std.data.DataError`. Boolean parsing accepts only
  `true` and `false`; callers can request trimming explicitly.
- String length agrees with `len`: count Unicode scalar values, not grapheme
  clusters. Prefix, suffix, and membership use exact literal matching. An
  empty search string matches. String membership now implements the String
  domain already accepted by the checker, including embedded NUL bytes.
- `trim` removes only space, tab, LF, CR, vertical tab, and form feed.
  ASCII case conversion changes only A–Z or a–z. All non-ASCII bytes remain
  unchanged. There is no Unicode normalization.
- `split` rejects an empty separator, preserves empty fields and trailing
  fields, and returns one empty field for empty input. Separators are literal
  Strings, not regular expressions.
- `repeated` returns an empty String for zero count or an empty receiver.
  A result whose byte allocation, including its terminator, exceeds `SIZE_MAX`
  returns DataError. Genuine allocation failure remains a fatal runtime
  context error, not a successful value or a fabricated domain error.
- The public names `negated` and `repeated` avoid reserved language keywords.
  Methods are pure and non-mutating.

The existing native test driver accepts `--prelude` for a focused helper run.
Its default run also includes those assertions. The WASI driver exercises the
same pure operations. Focused compiled tests observe every prelude entry in
ORC, native code, and WASI. This extension does not require another broad review
or a separate coverage build tree.

## Approved UTC DateTime extension

The DateTime class, factories, and non-mutating manipulation methods live in
Pear. Use ordinary factories instead of new static-method syntax. The raw
`DateTime(Int)` constructor stores its immutable millisecond field without
validation. Factories and range-sensitive methods validate it and return
canonical `std.temporal.TimeError` failures. Existing constructor lowering does
not support a failing constructor consistently, so this extension does not
change constructor semantics.

`std.temporal.parts(Int)` returns seven Int values: year, month, day, hour,
minute, second, millisecond. `from_parts` accepts the same order and returns
Unix milliseconds. These wrappers call typed private primitives through the
existing dispatch ABI. Pure calendar conversion uses the proleptic Gregorian
calendar, UTC, and years 0000–9999. Year 0000 is a leap year. Invalid days,
leap seconds, and out-of-range fields return TimeError without normalization.
Negative timestamps use floor-day division. Int64 extremes are rejected
before arithmetic can overflow. Parse, format, parts, and from_parts share the
same calendar validation on native and WASI targets.

Implicit prelude names come from exported top-level source declarations, not
a hardcoded list of DateTime factories. Local declarations, lexical values,
and explicit imports take precedence. Private helpers remain private.
Canonical symbols and ordinary dependency edges keep implicit names in the
existing cache model. Primitive receiver names can also be shadowed by values.

The native driver accepts `--temporal-values` for deterministic component,
range, leap, negative-epoch, parse/format, and allocation-failure cases.
The existing WASI driver includes component conversion cases. Compiled Pear
tests exercise the public class, factories, prototype methods, arithmetic
guards, and private source helper on ORC, native, and WASI. The coordinator
owns the one consolidated full test run and authorized push.
