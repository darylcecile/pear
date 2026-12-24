# Regular expressions

Import `std.regex`. Compile a pattern once, then reuse it for each input.
`is_match` searches **anywhere** in a string. Anchor both ends with `^` and
`$` to check the whole string.

```pear
import std.regex as regex

let rule = try regex.compile("item-[0-9]+$")
log(regex.is_match(rule, "order item-42"))  // true
log(regex.is_match(rule, "item-42x"))       // false
```

`compile(pattern: String) -> Regex fails RegexError` returns an opaque,
linear `Regex`. `is_match(regex: Regex, text: String) -> Bool` borrows
both arguments. Pear releases the compiled program with its owner.
For a pattern from a user, handle the error instead of treating it as a miss:

```pear
import std.regex as regex

match regex.compile("[z-a]") {
  Ok(rule) => log(regex.is_match(rule, "pear"))
  Err(error) => log(error.message)
}
```

## Pattern syntax

Patterns are case-sensitive. Literals, ranges and `.` operate on Unicode
scalar values, not bytes or grapheme clusters. There is no normalization.
`^.$` matches `🍐`, but not an `e` followed by a combining accent.
Embedded NULs are ordinary characters. Double the backslash in a Pear
string: `"^\\d+$"` matches one or more ASCII digits.

| Pattern | Meaning |
| --- | --- |
| `.` | One scalar except line feed. |
| `^`, `$` | Absolute start or end. A final newline is part of the text. |
| `[a-zA-Z_]`, `[^0-9]` | One member of a class, or one nonmember. Ranges are inclusive. Put a literal `-` first or last, or escape it. |
| `\d`, `\w`, `\s` | ASCII digits, ASCII letters/digits/underscore, or ASCII whitespace (space and U+0009–U+000D). Uppercase `\D`, `\W`, `\S` negate these sets. |
| `\n`, `\r`, `\t`, `\.` | Line feed, carriage return, tab, or a literal metacharacter. Use `\\` to match a backslash. |
| `(pear\|plum)s?` | Match either fruit. Save the fruit name without the optional `s`. |
| `(?:pear\|plum)s?` | Group the same alternatives without saving the name. |
| `*`, `+`, `?` | Zero or more, one or more, or zero or one of the preceding atom or group. |
| `a{3}`, `a{2,4}`, `a{2,}` | Exactly three, two to four, or at least two copies of `a`. |
| `\b`, `\B` | A boundary between a word and a nonword, or any other position. Word characters are the ASCII set `\w`. Outside the string counts as nonword. |
| `\p{L}`, `\P{Nd}` | A Unicode letter, or any scalar except a Unicode decimal digit. You can use these in a class. |

The empty pattern matches every string. Empty groups and alternatives,
repeated quantifiers, reversed ranges, invalid escapes, and unmatched
delimiters make `regex.compile` return `Err(RegexError)`.
Use [String methods](standard-library.md#value-methods) for fixed text.

## Read a match

Use `captures` to extract fields. Check the list before you index it.
An empty list means that the pattern did not match.

```pear
import std.regex as regex

let code = try regex.compile("item-(\\p{L}{2,4})([0-9]+)?(?=!)")
let parts = try regex.captures(code, "🍐item-東京42!")
if len(parts) > 0 {
  log(parts[0].text)     // item-東京42
  log(parts[1].text)     // 東京
  log(parts[1].begin)    // 6
  log(parts[1].end)      // 8
  log(parts[2].matched)  // true
}
```

`captures(regex: Regex, text: String) -> List[Capture] fails RegexError`
returns the first match. Entry `0` holds the whole match. Count opening
parentheses from `1` for the other entries. Do not count `(?:...)`, flags
or lookarounds.

`begin` and `end` are zero-based Unicode scalar positions. `end` is the
first position after the match. A group that did not participate has
`matched = false`, empty `text` and two zero positions. A group that matched
an empty string has `matched = true` and equal positions.

The earliest start wins. At that start, Pear tries alternatives from left
to right. For example, `(a|ab)` matches `a` in `ab`. Repetitions are greedy:
`(a+)a` saves `aa` in `aaa`. A repeated group saves its last match.
For `*` and `+`, an empty iteration does not replace a preceding match
that consumed text. For example, `(a?)*` saves `a` in `aaa`. On empty
input, that group matches the empty string.
To check that two fields are equal, compare their `.text` values in Pear.
Patterns cannot refer back to captured text with `\1`.

## Set flags

Use `(?i)` for ASCII case-insensitive literals and ranges. Use `(?m)` to
let `^` and `$` also match after and before a line feed. Use `(?s)` to make
`.` match a line feed. Combine flags with `(?im)`. Clear a flag with `(?-i)`.

Flags affect the rest of the current group. Use `(?i:...)` to limit a flag
to one part of the pattern:

```pear
import std.regex as regex

let rule = try regex.compile("^(?i:id)-[A-Z]{2}$")
log(regex.is_match(rule, "Id-AB"))  // true
log(regex.is_match(rule, "ID-ab"))  // false
```

### Select Unicode categories

Use `\p{Nd}` instead of `\d` for decimal digits from all scripts.
Category names are case-sensitive. `i` does not change a category.
Pear uses the same Unicode 15.0.0 data on all targets.

| Category | Also written as | Subcategories |
| --- | --- | --- |
| `L` | `Letter` | `Lu`, `Ll`, `Lt`, `Lm`, `Lo` |
| `M` | `Mark` | `Mn`, `Mc`, `Me` |
| `N` | `Number` | `Nd`, `Nl`, `No` |
| `P` | `Punctuation` | `Pc`, `Pd`, `Ps`, `Pe`, `Pi`, `Pf`, `Po` |
| `S` | `Symbol` | `Sm`, `Sc`, `Sk`, `So` |
| `Z` | `Separator` | `Zs`, `Zl`, `Zp` |
| `C` | `Other` | `Cc`, `Cf`, `Cs`, `Co`, `Cn` |

## Check adjacent text

A lookaround checks text without including it in the match.
Use `(?=...)` to require text on the right. Use `(?!...)` to exclude it.
Use `(?<=...)` and `(?<!...)` for the same checks on the left.

```pear
import std.regex as regex

let price = try regex.compile("(?<=USD )[0-9]+(?![0-9.])")
log(regex.is_match(price, "USD 42"))     // true
log(regex.is_match(price, "USD 42.50"))  // false
```

Use 1 to 16 scalars in each lookaround. You can use literals, `.`, classes,
shorthands and Unicode categories. You cannot use groups, alternatives,
assertions or repetitions inside a lookaround. Write `\d\d` instead of
`\d{2}` there. These rules bound the work at each position.

## Bounds and performance

`compile` rejects patterns over 4,096 UTF-8 bytes, more than 32 nested
groups, counts over 512, or more than 512 compiled states. A count copies
the preceding states. For example, `a{512}` fits. `(?:ab){512}` does not.
A class needs one state plus one per member or range. Each capturing group
adds two states. Use `(?:...)` if you need only grouping.

`captures` accepts up to 16 groups. The whole match and all groups can
return at most 8 MiB of text in total. Overlapping fields count separately.
These limits return `RegexError`. An allocation failure is a runtime fault.
Use `is_match` if you need only a yes or no. It does not store group
positions or copy text. The two capture limits do not apply to `is_match`.

The runtime compiles a Thompson state machine. Each search visits any one
state at most once per input position, even for `^(a+)+$` and `(a?)*`.
It does not backtrack or use recursive calls to search. For *p* states and
*n* input bytes, worst-case work is O((p + 1) × (n + 1)). Search memory
does not grow with the input. Backreferences would require comparisons
against arbitrary amounts of earlier text. Pear excludes them to keep
this bound.
Limit request and input sizes separately when accepting untrusted text.

With a required leading ASCII literal, the matcher can skip to candidate
starts when no earlier match remains active. It uses NEON on little-endian
ARM64 (including Apple Silicon) or SSE2 on x86 when enabled by the compiler.
Both check the first and last prefix bytes at 16 positions at once, then
verify each candidate in order. Short tails, WASI, and targets without
either instruction set use scalar scanning.
Patterns that start with an anchor, class or alternative use the general
matcher. Do not expect a SIMD speedup on every pattern.

## Reproduce the comparison

From the repository root, use the native runtime dependencies and an
optimizing C compiler:

```sh
mkdir -p target
"${PEAR_CLANG:-clang-20}" -std=c11 -O3 -pthread benchmarks/regex.c -o target/regex-bench -lcurl -lcrypto -lm
target/regex-bench
```

On macOS, use this command instead:

```sh
mkdir -p target
openssl=$(brew --prefix openssl@3)
"$(brew --prefix llvm@20)/bin/clang" -std=c11 -O3 -isystem "$openssl/include" \
  benchmarks/regex.c -o target/regex-bench -lcurl "$openssl/lib/libcrypto.3.dylib"
target/regex-bench
```

The [benchmark](../benchmarks/regex.c) checks the public runtime result,
then checks each timed search. After a warmup it prints the median of seven
batches in microseconds per search. The 1 MiB cases use `item-[0-9]+$` with
no match, a late match, and frequent false candidates. They alternate scalar
and native SIMD (NEON or SSE2) scans in the same binary when available.
The ratio is scalar time divided by SIMD time. Two 32 KiB cases measure the
general matcher (NFA): a near miss for `^(a|aa)+$` and a match with flags
and lookahead. Neither has a prefix, so there is no SIMD comparison.
A separate 1 MiB case times `captures` with Unicode fields using the build's
default scanner. It includes result construction, checks and cleanup.

Timing excludes pattern compilation, input validation, Pear call overhead
and JIT startup. Compare runs on the same
CPU with the same compiler and flags. A scalar-only build reports one column;
add `-DPEAR_REGEX_SCALAR` to force it.
The compiler can optimize this build differently. Compare its times with
both columns from the SIMD build on the same machine.

For native sanitizer tests, run `bash .groundwork/scripts/check-runtime.sh`
on Linux. On macOS, follow the [Apple Silicon checks](https://github.com/darylcecile/pear/blob/main/.groundwork/guides/releases.md#journey).
Use `bash .groundwork/scripts/check-runtime-wasm.sh` for WASI
and `cargo test -p pear-backend --test stdlib regex_compiles_once` for
the [Pear wrappers](../stdlib/std/regex.pr) on all three targets.
