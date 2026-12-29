# Values, expressions and control flow

Use one example at a time in `main.pr`. Run `pear run main.pr`.
See [Start with Pear](getting-started.md) for setup.

[Types](#choose-a-type) · [Operators](#combine-values) ·
[Branches](#choose-a-branch) · [Loops](#repeat-work) ·
[Collections](#choose-a-collection) · [Functions](#call-a-function) ·
[Lambdas](#pass-a-function) · [Generics](#reuse-code-for-different-types)

## Choose a type

Use `let` for a fixed name. Use `var` if you must assign another value.
Pear infers the type from the initial value. Add `: Type` to specify it.

| Type | Example | Use |
| --- | --- | --- |
| `Nat` | `42`, `42n`, `1_000`, `0xFF` | Counts and indices, from 0 to 2⁶⁴ − 1. |
| `Int` | `-3`, `let year: Int = 2026` | Signed integers, from −2⁶³ to 2⁶³ − 1. |
| `Float` | `1.25`, `2.5e-3` | Approximate numbers with 64-bit floating point. |
| `Bool` | `true`, `false` | Conditions. |
| `String` | `"pear"` | UTF-8 text. `Text` names the same type. |
| `Bytes` | `"pear".bytes()` | Binary data, such as a file payload. |
| `Unit` | `()` | No useful result, for example after `log`. |

Use decimal digits, or `0x` and hexadecimal digits for a whole number.
For example, `0x1F350` equals `127824`. Put `_` only between digits.
Pear normally infers `Nat` for a nonnegative integer literal.
Use an `Int` annotation before you subtract if the result can be negative.
Use a [refinement](language.md#07-refinement-types-and-results) for a smaller range.

```pear
let balance: Int = 3
let cost: Int = 5
log(balance - cost)             // -2
let quantity: Nat = 4
log(try quantity.to_int() - 5)  // -1
```

Use `.to_int()` or `.to_nat()` to convert a value. The conversion can fail.
For example, `Nat` cannot hold a negative number.
Use `try` to pass the error on. Use `match` to [handle it here](#choose-a-branch).

### Text and bytes

Use double quotes. Escape a quote with `\"` and a backslash with `\\`.
Use `\n`, `\r`, `\t`, `\0` and `\u{hex}` for special characters.

```pear
let word = "  Café  ".trim()
log(word[3])                    // é
log(len(word))                  // 4
log(len(word.bytes()))          // 5
log(word.replace("C", "c"))     // café
log(word)                       // Café
```

String indices count Unicode scalar values, not bytes or visible characters.
Each index selects a `String`. A byte index selects a `Nat` from 0 to 255.
Indices start at zero. Check `index < len(value)` before a read.
An out-of-range read stops execution.
See [String methods](standard-library.md#string-methods) for splitting and parsing.

## Combine values

Pear groups operators in this order, from strongest to weakest.
Use parentheses to show the intended order.

| Operators | Meaning |
| --- | --- |
| `f(x)` `a.b` `a[i]` `a with { field: value }` | Call, select, index or make an independent object. |
| `try` `await` `async` `spawn` | Propagate an error, wait for a task or start one. |
| `**` and unary `+` `-` | Raise to a power or apply a sign. `-2 ** 2` gives `-4`. |
| `*` `/` `%` | Multiply, divide or take the remainder. |
| `+` `-` | Add or subtract numbers. Use `+` also to join strings. |
| `==` `!=` `<` `<=` `>` `>=` `in` | Compare values or test membership. |
| `not` | Reverse a Boolean result. `not a == b` means `not (a == b)`. |
| `and` | Both conditions must be true. |
| `or` | At least one condition must be true. |
| `implies` | If the left condition holds, the right condition must hold. |

`!`, `&&` and `||` mean `not`, `and` and `or`.
`and`, `or` and `implies` skip the right operand if the left decides the result.
`**` and `implies` group from the right. Arithmetic at the other levels groups
from the left. A comparison chain tests adjacent pairs.

```pear
let n: Int = 15
log(0 <= n < 20)            // true
log(n != 0 and 60 / n > 2)  // true, safe even if n changes to zero
log(2 ** 3 ** 2)            // 512
log(-7 / 2)                 // -3
log(-7 % 2)                 // -1
```

Use the same numeric type for both operands.
Integer division rounds toward zero. Integer overflow and division by zero
are errors, not `Err` results. A `Nat` subtraction below zero also fails.
Use `=` to assign a value, not to compare it.
Use `+=`, `-=`, `*=`, `/=` or `%=` to update a writable target.

## Choose a branch

Use `if` for a Boolean condition. Use `else if` for more tests in a statement.
To select a value, use `if ... else` with compatible results in both branches.
Use `match` for a value with more than two alternatives.

```pear
let count = 3
let unit = if count == 1 { "pear" } else { "pears" }
if count == 0 {
  log("empty")
} else if count < 10 {
  log(count.to_string() + " " + unit)
} else {
  log("full box")
}
```

Use `match` to inspect a value and bind its parts. The first matching arm
whose `if` condition holds supplies the result. `_` ignores a value.

```pear
let message = match "84".to_int() {
  Ok(n) if n >= 80 => "passed"
  Ok(_) => "retry"
  Err(_) => "invalid number"
}
log(message)  // passed
```

Keep the second `Ok` arm. The guard can reject a valid number.
The name `n` exists only in its arm. Use a block after `=>` for several steps.
You can also match literals and tuples:

```pear
match (true, false) {
  (true, true) => log("both")
  (true, _) => log("first only")
  _ => log("not the first")
}
```

## Repeat work

- Use `repeat n` for a known count. `repeat 0` skips the block.
- Use `for item in items` to visit each item of a list, set, map, string or `Bytes`.
- Use `while condition` if the next step depends on the last result.
  Pear tests the condition before each iteration.
- Use `continue` to skip the rest of one iteration. Use `break` to leave the loop.

```pear
import std.data as data

var total: Int = 0
for n in data.range(1, 10) {
  if n == 5 { break }
  if n.is_even() { continue }
  total += n
}
log(total)  // 4, from 1 + 3
```

`range(1, 10)` gives the integers from 1 through 9. A `for` loop directly over
`range` counts without building a list, so a large range uses no extra memory.
Elsewhere, `range` builds a list. Use `repeat` if you need only the count.

A map gives each key with its value. `Bytes` gives each byte as a `Nat`.

```pear
for (name, count) in {"pear": 3, "plum": 4} {
  log(name + ": " + count.to_string())
}
for byte in "Hi".bytes() { log(byte) }  // 72, then 105
```

Use an iterator to read a list in separate steps. It holds an independent
copy. `next` changes the iterator, so it needs `mut`.

```pear
import std.data as data

var cursor = data.iterator(["pear", "plum"])
while true {
  match data.next(mut cursor) {
    Ok(item) => log(item)
    Err(_) => { break }
  }
}
```

Here `Err` means `EndOfIteration`. Do not assume that another API uses
`Err` to signal the end of its input.

## Choose a collection

| Need | Type and example | Access |
| --- | --- | --- |
| A fixed group of different values | `(String, Nat)` → `("pear", 3)` | Bind the parts or use a constant index. |
| An ordered sequence | `List[Int]` → `[1, -2, 1]` | Use a `Nat` index or `for`. |
| Distinct values | `Set[Nat]` → `set { 1, 2, 1 }` | Test membership with `in`. |
| Values by key | `Map[String, Nat]` → `{"pear": 3}` | Test the key with `in`. Read with `get` or `[]`. |

```pear
import std.data as data

let (fruit, count) = ("pear", 3)
var stock: Map[String, Nat] = {}
data.put(mut stock, fruit, count)
data.put(mut stock, "plum", 4)
for key in data.keys(stock) {
  log(key + ": " + stock[key].to_string())
}
match data.get(stock, "fig") {
  Ok(n) => log(n)
  Err(reason) => log("no entry")
}
```

`put` replaces an existing value for the same key.
`keys` gives the keys in insertion order.
Use `for (key, value) in stock` to visit both without a second lookup.
Use `data.get` if the key can be absent. `stock["fig"]` stops this script.

```pear
import std.data as data

var readings: List[Int] = [3, -1, 3]
readings[0] = 2
log(data.sort(readings))     // [-1, 2, 3]
log(readings)                // [2, -1, 3]
log(len(set { 3, 3, 2 }))    // 2
log("ear" in "pear")         // true
```

An expected type applies to fresh literal members, even in nested values,
arguments and results. For example, `let rows: List[List[Int]] = [[1], [-2]]`
uses `Int` in both lists. This rule does not convert an existing `List[Nat]`
or a bound `Nat` member to `Int`.
Specify the type for empty collections, for example `let ids: List[Nat] = []`.
Check the [data API](standard-library.md#data) before you store a resource.
Operations such as `sort` copy the elements.

## Call a function

Use a parameter for each input. Give a default value for an optional input.
Use argument names when two inputs have the same type.

```pear
fn quote(quantity: Nat, cents: Nat = 25) -> Nat {
  quantity * cents
}

log(quote(3))                        // 75
log(quote(cents: 30, quantity: 4))   // 120
let cost = quote
log(cost(2, 10))                     // 20
```

`quote` is a function value. `quote(3)` calls it.
An alias such as `cost` keeps the function's type and permissions.
Use `(items[index])(arg)` to call a function from a list.
Without the parentheses, Pear can read `index` as a type argument.

## Pass a function

Use a lambda, `fn(...) { ... }`, for a short local operation.
A lambda that uses an outer name forms a closure.

```pear
fn price(base: Int) -> Int {
  let add = fn(extra: Int) -> Int { base + extra }
  add(2)
}
log(price(40))  // 42
```

Here `add` captures `base`. Keep captured owners alive while the closure
needs them. Storing a closure in a field does not end its borrows.
Do not return a closure that borrows a local value.

You can specify a function type. The type is optional for a local value.
Pass the name `add` to give another function the operation.
Use `add(1)` to do the operation now.

```pear
fn add(n: Nat) -> Nat { n + 1 }
fn update(n: Nat, change: fn(Nat) -> Nat) -> Nat { change(n) }

let inferred = add
let action: fn(Nat) -> Nat = add
log(update(1, action))  // 2
```

Write the parameter types in call order. Do not include parameter names.
Use `ref` (the default), `mut` or `take` for each parameter.
For example, `type Update = fn(mut Nat) -> Unit` permits a change to the number.
An annotation can specify one effect and one error type:
`fn() -> String uses Input fails ReadError`. It cannot hide an effect,
a possible failure or a borrow. Use a type alias to separate a returned
function's contract from that of the function that returns it.

Use `std.concurrency.Callback[T]` for a pure function with no arguments
that returns `T` and cannot fail. Calling it does not start a task.

```pear
import std.concurrency.{Callback}

fn twice(next: Callback[Int]) -> Int { next() + next() }
fn seven() -> Int { 7 }

log(twice(seven))                 // 14
log(twice(fn() -> Int { 3 }))     // 6
```

Do not use `Callback[T]` for a function with parameters or a `fails` contract.
A callback that captures a global value can also fail the type check.
If it needs an input, bind that input locally inside a function.
To start a callback without waiting for it, write `async next()`.
See [tasks](language.md#06-concurrent-tasks).

## Reuse code for different types

Use a type parameter when the operation does not depend on one concrete type.
Use a type alias to name a common shape. The [class](language.md#03-structs-classes-and-prototypes)
below takes ownership of its field.

```pear
type Pair[T] = (T, T)
class Box[T] { construct(take value: T) {} }
fn unpack[T](take box: Box[T]) -> T { box.value }

let coords: Pair[Int] = (4, -3)
let box = Box(take coords)
let point = unpack(take box)
log(point[1])                    // -3

let fruit = Box(take "pear")
log(unpack[String](take fruit))  // pear
```

`T` has the same meaning at each use in one call.
In the first call, Pear infers `Pair[Int]`. The second call names `String`
explicitly. Supply type arguments in brackets if the values do not determine
them, as in `data.list[Int]()` after `import std.data as data`.
`take` transfers [ownership](language.md#04-ownership-and-borrows) of each box.

A generic function must return the type it declares.
Operations in its body can restrict the permitted types.
For example, `std.data.sort` needs ordered, copyable elements.
Renaming a function or passing it through a generic field keeps these limits.
See [library contracts](language.md#required-standard-library-coverage).
