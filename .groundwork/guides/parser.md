# Pear syntax and formatting

## Entry points

`pear_parser::parse(&SourceFile)` returns a complete `Program` or diagnostics.
`pear_parser::format(&SourceFile)` returns valid source or the same syntax errors.
Both functions use the shared AST. The parser does not run type or proof checks.

Use `cargo test -p pear-parser` for the syntax check.
Use `cargo fmt -p pear-parser -- --check` for the Rust style check.
Use the workspace coverage check to measure all implementation files.
Test counts do not establish a coverage percentage.

## Syntax

The lexer reads UTF-8. Positions count Unicode code points, not bytes.
Line and column numbers start at one. The end of each span is exclusive.
The lexer retains line comments and nested block comments for formatting.
It decodes string escapes for the AST and retains the source spelling.

Braces define blocks. A newline or semicolon separates simple statements.
A closing block can separate two compound statements on one line.
Newlines are allowed in delimited lists and after an operator.
An incomplete token or declaration produces a P0xx diagnostic.
A syntax tree is not returned after an error.
The parser limits recursive syntax nesting to 32 levels.
One expression level can contain at most 128 consecutive operations.

`async` is a contextual keyword. It is a prefix before a name, a literal, or a
spaced `(` or `[`. `async(x)` and `async[T](x)` call a function named `async`.
`async fn` produces P002.

The parser implements the declarations and expressions in the
[shared contract](architecture.md#syntax-contract).
An omitted result type remains `None` in `FunctionDecl`.
The checker gives this declaration the specified Unit result.
The final expression remains an expression statement, not an inserted return.
Constructor parameters stay in the constructor. The checker creates their fields.

The parser uses precedence to form expression trees.
Exponentiation and implication associate to the right.
A comparison chain stores each operand once.
Parentheses prevent one comparison chain from joining another.
Call arguments retain their labels and ownership modes.
A call without a mode uses `Ownership::Ref`.
Round-trip optional `fn(T) -> R` annotations, including nested callbacks,
parameter modes, `uses` and `fails`. Check that the result arrow is required.

`callee[Type](arguments)` supplies explicit type arguments.
Use `(values[index])(arguments)` to call a value selected by an index when the
index can also be read as a type name.
An integer that fits Int uses `Literal::Int`.
A larger integer uses `Literal::Nat` if it fits Nat.
The `n` suffix selects Nat explicitly.
The checker applies contextual numeric types.

## Formatter

The formatter first parses the source.
The parser records block and statement boundaries.
The formatter uses those boundaries, not the input indentation.
It writes two spaces for each block level.
It does not alter a string token or a comment body.
It retains the order of tokens.
It replaces statement semicolons with line breaks.
It retains commas, including trailing commas.
It keeps one blank line between statements or comments when the source has one.
Repeated formatting produces identical text.

The tests compare AST structure before and after formatting.
The comparison excludes only source spans and fresh node IDs.
It does not exclude expressions, declarations, patterns, or literal values.

## Test cases

`crates/pear-parser/tests/syntax.rs` checks the following cases:

- All Pear blocks in the proposal and all source fixtures under `examples/`.
- Typed declarations, generics, imports, exports, classes, and prototypes.
- Effects, providers, ownership modes, task syntax, and result matches.
- `async` as a prefix and as an ordinary name.
- State transitions, guards, and required model properties.
- Collections, calls, lambdas, control flow, operators, and assignments.
- Literal bounds, escapes, and Unicode source ranges.
- Invalid tokens, invalid syntax, truncated inputs, and the nesting limit.
- Finite expression combinations and formatter equivalence and idempotence.

These checks establish syntax behavior only.
They do not establish type safety, native execution, or model proofs.
