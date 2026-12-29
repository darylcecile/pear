use pear_core::{SourceFile, ast::*};
use pear_parser::{format, parse};
use serde_json::Value;
use std::{fs, path::Path};

fn program(text: &str) -> Program {
    parse(&SourceFile::new("test.pr", text)).unwrap_or_else(|errors| panic!("{text}\n{errors:#?}"))
}

fn expression(text: &str) -> Expr {
    let mut ast = program(text);
    match ast.statements.remove(0).kind {
        StmtKind::Expression(expr) => expr,
        other => panic!("Expected an expression: {other:?}"),
    }
}

fn ast_value(program: &Program) -> Value {
    fn strip(value: &mut Value) {
        match value {
            Value::Object(object) => {
                object.remove("id");
                object.remove("span");
                object.values_mut().for_each(strip);
            }
            Value::Array(values) => values.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut value = serde_json::to_value(program).unwrap();
    strip(&mut value);
    value
}

fn round_trip(text: &str) -> String {
    let source = SourceFile::new("test.pr", text);
    let before = parse(&source).unwrap_or_else(|errors| panic!("{text}\n{errors:#?}"));
    let formatted = format(&source).unwrap();
    let source = SourceFile::new("test.pr", &formatted);
    let after = parse(&source).unwrap_or_else(|errors| panic!("{formatted}\n{errors:#?}"));
    assert_eq!(ast_value(&before), ast_value(&after), "{text}\n{formatted}");
    assert_eq!(formatted, format(&source).unwrap(), "{text}");
    formatted
}

#[test]
fn async_wraps_the_outer_call_and_stays_an_identifier_elsewhere() {
    let ExprKind::Binary { left, .. } = expression("try await async files.read(make()) + 1").kind
    else {
        panic!()
    };
    let ExprKind::Try(value) = left.kind else {
        panic!()
    };
    let ExprKind::Await(value) = value.kind else {
        panic!()
    };
    let ExprKind::Async(value) = value.kind else {
        panic!()
    };
    let ExprKind::Call {
        callee, arguments, ..
    } = value.kind
    else {
        panic!()
    };
    assert!(matches!(callee.kind, ExprKind::Member { name, .. } if name == "read"));
    assert!(matches!(arguments[0].value.kind, ExprKind::Call { .. }));
    let text = "import async as jobs\nfn async[T](task:T)->T {task}\nlet task=async [Nat](1)\nlet async=async (task)\nif async in [1] {log(async)}\nasync (callbacks[0])()\nasync \"text\".trim()\nlet ref_to_fn=async\nlog(ref_to_fn)";
    let formatted = round_trip(text);
    assert!(formatted.contains("async[Nat](1)"));
    assert!(formatted.contains("async(task)"));
    assert!(formatted.contains("async (callbacks[0])()"));
    let errors = parse(&SourceFile::new("test.pr", "async fn work() {}")).unwrap_err();
    assert!(errors[0].message.contains("async work()"));
}

#[test]
fn struct_fields_keep_types_defaults_and_source_ranges() {
    let text = "export struct Size(columns:Nat,\n rows:Nat=24,); struct Label(text:String)\n\
                let struct = Size(80)\nSize(rows: 32, columns: struct.columns)\n\
                struct with { rows: 25 }\nfn struct(struct: Nat) { struct }\nstruct(struct: 2)";
    let ast = program(text);
    let StmtKind::Class(size) = &ast.statements[0].kind else {
        panic!()
    };
    assert!(size.is_struct && size.exported && size.fields.is_empty());
    let constructor = size.constructor.as_ref().unwrap();
    assert_eq!(constructor.name, "construct");
    assert!(constructor.body.is_none());
    assert_eq!(constructor.span.start.offset, text.find("Size").unwrap());
    assert_eq!(constructor.span.end.offset, text.find(';').unwrap());
    let [columns, rows] = constructor.parameters.as_slice() else {
        panic!()
    };
    assert_eq!(columns.name, "columns");
    assert_eq!(columns.mode, Ownership::Ref);
    assert_eq!(columns.annotation.as_ref().unwrap().name, "Nat");
    assert_eq!(
        &text[rows.span.start.offset..rows.span.end.offset],
        "rows:Nat=24"
    );
    assert_eq!(
        rows.default.as_ref().unwrap().kind,
        ExprKind::Literal(Literal::Int(24))
    );
    assert!(round_trip(text).starts_with(
        "export struct Size(columns: Nat, rows: Nat = 24,)\nstruct Label(text: String)\n"
    ));
}

#[test]
fn view_declarations_widget_calls_and_keyed_loops() {
    let ast = program(
        r#"
export cached view Panel[T](mut items: List[T], content: View) uses IO, files.Read {
  Column(gap: 12) {
    for item at i in mut items by item.id { Row() { Text(item.name) } }
    for by in items { content() }
    if ready() { Text("ready") }
  }
}
ui.draw(mut window, view { Panel(mut items) })
"#,
    );
    let StmtKind::View(view) = &ast.statements[0].kind else {
        panic!()
    };
    assert!(view.cached && view.function.exported);
    assert_eq!(view.function.type_parameters, ["T"]);
    assert_eq!(view.function.uses, ["IO", "files.Read"]);
    let StmtKind::Widget { call, children } =
        &view.function.body.as_ref().unwrap().statements[0].kind
    else {
        panic!()
    };
    assert!(matches!(&call.kind, ExprKind::Call { .. }));
    let StmtKind::ViewFor {
        item,
        index,
        mutable,
        key,
        body,
        ..
    } = &children.statements[0].kind
    else {
        panic!()
    };
    assert_eq!(item, "item");
    assert_eq!(index.as_deref(), Some("i"));
    assert!(*mutable && key.is_some());
    assert!(matches!(body.statements[0].kind, StmtKind::Widget { .. }));
    assert!(matches!(children.statements[1].kind, StmtKind::For { .. }));
    assert!(matches!(children.statements[2].kind, StmtKind::If { .. }));
    let StmtKind::Expression(Expr {
        kind: ExprKind::Call { arguments, .. },
        ..
    }) = &ast.statements[1].kind
    else {
        panic!()
    };
    assert!(matches!(arguments[1].value.kind, ExprKind::ViewBlock(_)));
}

#[test]
fn view_words_remain_identifiers_at_old_grammar_boundaries() {
    let source = r#"
fn view(at: Bool, by: Bool, cached: Bool) { return by }
var view = true
view = by(at: view, by: cached)
cached.view = view(cached: at, view: by)
if cached and not view { by() }
while view { break }
repeat view { log(at) }
for by in view { log(by) }
match view { _ => cached }
provide E = view { at() }
cached
view
{"existing": 1}
view()
{}
"#;
    let printed = round_trip(source);
    assert!(printed.contains("if cached and not view {"));
    assert!(printed.contains("view = by(at: view, by: cached)"));
    assert!(printed.contains("view()\n{}"));
}

#[test]
fn view_formatting_preserves_comments_boundaries_and_contextual_spacing() {
    let printed = round_trip(
        r#"export cached view Rows[T](mut view:List[T]) uses IO {
        kit.Column(style: Style() with {gap:2}) { // heading
            for by at at in mut view by (by.id,at) { Row() { Text(by) } }
            for at in view by [at] { /* row */ Text(at) }
            if ready()
              { match view { _ => Row() { Text("ready") } } }
            Button("click",on_click:fn(){ let by = style[at]; log(by) })
        }
        Row()
        {"independent map":1}
    }
    ui.draw(mut window,view { Rows(mut view) })
    by(1)
    by[at]"#,
    );
    assert!(printed.contains("for by at at in mut view by (by.id, at) {"));
    assert!(printed.contains("for at in view by [at] {"));
    assert!(printed.contains("// heading"));
    assert!(printed.contains("/* row */"));
    assert!(printed.contains("Row()\n  { \"independent map\": 1 }"));
    assert!(printed.ends_with("by(1)\nby[at]\n"));
}

#[test]
fn misplaced_widget_blocks_explain_where_to_put_them() {
    for text in [
        "Row() { Text(1) }",
        "view X() { let x = Row() { Text(1) } }",
        "view X() { wrap(Row() { Text(1) }) }",
        "view X() { if (Row() { Text(1) }) { Text(2) } }",
        "view X() { if ready() { Text(1) } { Text(2) } }",
        "view X() { if ready(view { Row() { Text(1) } }) { } }",
        "view X() { Button(on_click: fn() { Row() { Text(1) } }) }",
        "view X() { Button(on_click: fn() { ui.draw(mut w, view { Row() {} }) }) }",
        "view X() { Row()\n{ Text(1) } }",
    ] {
        let err = parse(&SourceFile::new("bad.pr", text)).unwrap_err();
        assert!(err[0].message.contains("child block"), "{text}: {err:?}");
    }
    for text in [
        "view X() -> Unit {}",
        "view X()",
        "view X() fails Error {}",
        "for x in mut xs {}",
        "view X() { for (first, second) at i in pairs {} }",
        "view X() { for obj.field in mut xs {} }",
    ] {
        assert!(parse(&SourceFile::new("bad.pr", text)).is_err(), "{text}");
    }
    round_trip("view V() { if ready() {} {\"map\":1}\nText(\"ok\") }");
}

#[test]
fn function_types_preserve_nested_signatures_and_ownership() {
    round_trip(
        "type Transform[T,R]=fn(T)->R\nfn apply(f:fn(mut Int,take String)->Nat uses IO fails Problem,n:Nat) {}",
    );
    round_trip("let callbacks: List[fn(fn(Nat) -> Nat) -> String] = []");
    for text in [
        "type F = fn(Nat)",
        "let f: fn(,) -> Int = g",
        "type F = fn() ->",
    ] {
        assert!(parse(&SourceFile::new("bad.pr", text)).is_err());
    }
}

#[test]
fn annotations_and_directives_have_explicit_targets_and_stable_formatting() {
    round_trip(
        "export macro get(path:String) on function {fn get_$target()->String{$path + \"$target\"} }",
    );
    round_trip(
        "macro routes on class { fn dispatch(path:String) { $each(get) { if path==$value(path) { self.$member() } } } }",
    );
    let source = "#runtime.bindings.net as sockets\n@note(\"water\") class Fruit { @key var id:Nat=0; @get(\"/\") fn home() -> Nat { id } }";
    let formatted = round_trip(source);
    assert!(formatted.contains("#runtime.bindings.net as sockets\n@note(\"water\")\nclass Fruit"));
    assert!(formatted.contains("  @get(\"/\")\n  fn home()"));
    for invalid in [
        "#other.bindings.net",
        "#runtime.bindings",
        "fn f() { #runtime.bindings.net }",
        "@tag let n = 1",
        "class C { @note construct() {} }",
        "fn f(){ @note fn g() {} }",
        "macro tag on method {}",
        "annotation note on anything",
        "log($target)",
        "macro x on function { fn empty() }",
        "macro x on function { log(1) }",
        "macro x on class { #runtime.bindings.net }",
        "macro x on class { @x fn f() {} }",
        "macro x on class { fn f() { $each(a) { $each(b) { log(1) } } } }",
        "fn local() { class Hidden { @tag fn f() {} } }",
    ] {
        assert!(
            parse(&SourceFile::new("invalid.pr", invalid)).is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn declarations_preserve_the_shared_contract() {
    let ast = program(
        r#"module orchard.fruit
import std.files.{Files, FileError}
import learning.quiz as quiz
export type Score = Int{ 0 <= self <= 100 }
export type Pair[T] = (T, T)
export fn read[T](ref x: T, mut y: Int = 2, take z: Text = "a") -> T uses Files, Other fails FileError, OtherError {
  return x
}
fn inspect(ref image: Image)
export class Box[T] {
  let tag: String = "box"
  var size: Int
  construct(value: T) { }
  destruct() { log("drop") }
  fn get() -> T { value }
}
export prototype base = Box(1)
export prototype String {
  fn first() -> String { self[0] }
}
export effect Files {
  fn read(path: String) -> String fails FileError
  fn write(path: String, content: String) fails FileError
}
"#,
    );
    assert_eq!(ast.module.as_deref(), Some("orchard.fruit"));
    let StmtKind::Function(function) = &ast.statements[4].kind else {
        panic!()
    };
    assert_eq!(function.name, "read");
    assert!(function.exported);
    assert_eq!(function.type_parameters, ["T"]);
    assert_eq!(
        function
            .parameters
            .iter()
            .map(|parameter| parameter.mode)
            .collect::<Vec<_>>(),
        [Ownership::Ref, Ownership::Mut, Ownership::Take]
    );
    assert_eq!(function.uses, ["Files", "Other"]);
    assert_eq!(function.fails.len(), 2);
    let StmtKind::Function(bodyless) = &ast.statements[5].kind else {
        panic!()
    };
    assert!(bodyless.body.is_none());
    assert!(bodyless.return_type.is_none());
    let StmtKind::Class(class) = &ast.statements[6].kind else {
        panic!()
    };
    assert!(!class.is_struct);
    let mut legacy = serde_json::to_value(class).unwrap();
    legacy.as_object_mut().unwrap().remove("is_struct");
    assert_eq!(&serde_json::from_value::<ClassDecl>(legacy).unwrap(), class);
    assert_eq!(class.fields.len(), 2);
    assert_eq!(class.constructor.as_ref().unwrap().name, "construct");
    assert_eq!(class.destructor.as_ref().unwrap().name, "destruct");
    assert_eq!(class.methods[0].name, "get");
    let StmtKind::Effect(effect) = &ast.statements[9].kind else {
        panic!()
    };
    assert!(
        effect
            .operations
            .iter()
            .all(|operation| operation.body.is_none())
    );
}

#[test]
fn state_transitions_and_model_properties_have_real_predicates() {
    let ast = program(
        r#"export state QuizAttempt {
 start Answering
 Answering on Submit(s: Score) -> Scored(s)
 Scored(s) on Continue if passed(s) -> Completed(s)
}
model QuizCompletion for QuizAttempt {
 always Completed(s) implies s >= 80
 always Answering() implies true
}
state Counter {
 start Counting(0)
 Counting(n) on Increment() -> Counting(n + 1)
}"#,
    );
    let StmtKind::State(state) = &ast.statements[0].kind else {
        panic!()
    };
    assert_eq!(state.start.name, "Answering");
    assert_eq!(state.transitions[0].parameters[0].name, "s");
    assert_eq!(state.transitions[1].source.bindings, ["s"]);
    assert!(state.transitions[1].guard.is_some());
    let StmtKind::Model(model) = &ast.statements[1].kind else {
        panic!()
    };
    assert!(model.required);
    assert_eq!(model.properties.len(), 2);
    assert!(
        matches!(&model.properties[0].predicate.kind, ExprKind::Binary { operator, .. } if operator == "implies")
    );
}

#[test]
fn control_flow_assignment_and_tasks() {
    let text = r#"
var (a, (b, c)) = (0, (1, 2))
repeat 10 { (a, b) = (b, a + b) }
while a < 20 {
 a += 1
 if a == 12 { continue } else if a == 15 { break } else { log(a) }
}
for (key, value) in pairs {
 values[key] *= value
 object.field -= 1
 a /= 2
 a %= 3
}
provide std.files.Files = Replay("saved") {
 scope {
  let task = spawn read("file")
  let value = try await task
  log(value)
 }
}
fn empty() { return }
let choose = fn(x: Int, y = 2) -> Int { x + y }
let choice = if true { 1 } else { 2 }
match choice {
 0 => 0,
 1 if true => { log(1); 1 }
 _ => 2
}
"#;
    let ast = program(text);
    assert!(matches!(ast.statements[1].kind, StmtKind::Repeat { .. }));
    assert!(matches!(ast.statements[2].kind, StmtKind::While { .. }));
    assert!(matches!(ast.statements[3].kind, StmtKind::For { .. }));
    assert!(matches!(ast.statements[4].kind, StmtKind::Provide { .. }));
    round_trip(text);
}

#[test]
fn expressions_cover_collections_calls_and_ownership() {
    for text in [
        "()",
        "(1,)",
        "(1, true, \"pear\")",
        "[1, 2, 3,]",
        "{}",
        "{\"a\": 1, \"b\": 2,}",
        "set{}",
        "set{1, 2,}",
        "object with { grams: 750, nested: base with { value: 2 } }",
        "call(ref x, mut y, take z, named: take object)",
        "map[Int, String](key: 1, value: \"pear\")",
        "values[1 + 2]",
        "values[index]",
        "values[(a, b)]",
        "library.name().field[0]",
        "set([1, 2])",
        "std.data.set([1])",
        "fn() { 1 }",
        "if false { 1 }",
        "if true { 1 } else if false { 2 } else { 3 }",
        "match x { Ok((a, b)) => a; Err(_) => b }",
        "match x { () => 0; -1 => 1; false => 2; \"x\" => 3; None() => 4 }",
    ] {
        round_trip(text);
    }
    let ExprKind::Call {
        arguments,
        type_arguments,
        ..
    } = expression("call[Int](mut x, take y)").kind
    else {
        panic!()
    };
    assert_eq!(arguments[0].mode, Ownership::Mut);
    assert_eq!(arguments[1].mode, Ownership::Take);
    assert_eq!(type_arguments[0].name, "Int");
}

#[test]
fn precedence_and_chains_do_not_change_evaluation_order() {
    let ExprKind::Binary {
        operator, right, ..
    } = expression("1 + 2 * 3 ** 4 ** 5").kind
    else {
        panic!()
    };
    assert_eq!(operator, "+");
    let ExprKind::Binary {
        operator, right, ..
    } = right.kind
    else {
        panic!()
    };
    assert_eq!(operator, "*");
    let ExprKind::Binary {
        operator, right, ..
    } = right.kind
    else {
        panic!()
    };
    assert_eq!(operator, "**");
    assert!(matches!(right.kind, ExprKind::Binary { operator, .. } if operator == "**"));
    let ExprKind::CompareChain {
        operands,
        operators,
    } = expression("0 <= next() < 100").kind
    else {
        panic!()
    };
    assert_eq!(operands.len(), 3);
    assert_eq!(operators, ["<=", "<"]);
    let ExprKind::CompareChain { operands, .. } = expression("(a < b) == true").kind else {
        panic!()
    };
    assert!(matches!(operands[0].kind, ExprKind::CompareChain { .. }));
    for text in [
        "true or false and not a == b implies false implies true",
        "a != b <= c > d >= e in values",
        "1 - 2 / 3 % 4",
        "-2 ** 2 + +3",
        "!false && true || false",
        "-(1 + 2)",
        "not (a or b)",
    ] {
        round_trip(text);
    }
}

#[test]
fn literal_values_and_boundaries() {
    let fixtures = [
        ("0", Literal::Int(0)),
        ("1_000", Literal::Int(1000)),
        ("9223372036854775807", Literal::Int(i64::MAX)),
        ("-9223372036854775808", Literal::Int(i64::MIN)),
        ("9223372036854775808", Literal::Nat(9223372036854775808)),
        ("18446744073709551615n", Literal::Nat(u64::MAX)),
        ("0n", Literal::Nat(0)),
        ("1.25e+2", Literal::Float(125.0)),
        ("12E-1", Literal::Float(1.2)),
        ("0x1F350", Literal::Int(0x1f350)),
        ("0xff_ffn", Literal::Nat(0xffff)),
        ("-0x8000000000000000", Literal::Int(i64::MIN)),
        ("0xffffffffffffffff", Literal::Nat(u64::MAX)),
        (
            r#""pear\n\r\t\0\"\\\u{1f350}""#,
            Literal::String("pear\n\r\t\0\"\\🍐".into()),
        ),
        ("\"first\nsecond\"", Literal::String("first\nsecond".into())),
    ];
    for (text, expected) in fixtures {
        assert_eq!(expression(text).kind, ExprKind::Literal(expected));
        round_trip(text);
    }
}

#[test]
fn malformed_hexadecimal_literals_are_rejected() {
    for text in [
        "0x",
        "0xg",
        "0x_1",
        "0x1_",
        "0x1__2",
        "0xn",
        "0x1.5",
        "0x10000000000000000",
    ] {
        assert!(parse(&SourceFile::new("hex.pr", text)).is_err(), "{text}");
    }
}

#[test]
fn unicode_ranges_use_code_points_and_exclusive_ends() {
    let ast = program("let café = \"🍐\"\r\n\tcafé + 2");
    assert_eq!(ast.statements[0].span.range(), [1, 1, 1, 15]);
    assert_eq!(ast.statements[1].span.range(), [2, 2, 2, 10]);
    let StmtKind::Expression(Expr {
        kind: ExprKind::Binary { left, .. },
        ..
    }) = &ast.statements[1].kind
    else {
        panic!()
    };
    assert_eq!(left.span.range(), [2, 2, 2, 6]);
    let errors = parse(&SourceFile::new("unicode.pr", "let café = 🍐")).unwrap_err();
    assert_eq!(errors[0].span.range(), [1, 12, 1, 13]);
    assert_eq!(errors[0].span.end.offset - errors[0].span.start.offset, 4);
    let errors = parse(&SourceFile::new("unicode.pr", "let café =")).unwrap_err();
    assert_eq!(errors[0].span.range(), [1, 11, 1, 11]);
}

#[test]
fn canonical_format_keeps_comments_strings_and_two_space_blocks() {
    let input = " // first\nfn fib(n:Nat)->Nat{var(a,b)=(0,1);repeat n{(a,b)=(b,a+b)}return a}//55\nlog(\"{ untouched // }\")\n";
    let actual = round_trip(input);
    assert_eq!(
        actual,
        "// first\nfn fib(n: Nat) -> Nat {\n  var (a, b) = (0, 1)\n  repeat n {\n    (a, b) = (b, a + b)\n  }\n  return a\n} //55\nlog(\"{ untouched // }\")\n"
    );
    let text = "/* top */\nfn f(){\n// before\nlet text=\" x  \\n🍐\"\n/* outer /* inner */ end */\nreturn text // end\n}\n// last";
    let formatted = round_trip(text);
    assert!(formatted.contains("/* outer /* inner */ end */"));
    assert!(formatted.contains("\" x  \\n🍐\""));
    assert!(formatted.contains("\n  // before\n"));
    round_trip("let x = 1 /* one\n two */\nlet y = 2");
    round_trip("let x = [1, // first\n2]\nif x[0] == 1 {} else {}");
    round_trip("let x = 1 + /* next */\n2");
    assert_eq!(round_trip("// spaces \t \n"), "// spaces \t \n");
    assert_eq!(round_trip(" \t\r\n"), "");
    assert_eq!(round_trip("log(1)\n\n\nlog(2)"), "log(1)\n\nlog(2)\n");
    assert_eq!(round_trip("// a\n\n// b\nlog(1)"), "// a\n\n// b\nlog(1)\n");
}

#[test]
fn malformed_syntax_produces_diagnostics() {
    for text in [
        "@",
        "\"unfinished",
        "/* unfinished",
        "\"\\x\"",
        "\"\\u12\"",
        "\"\\u{}\"",
        "\"\\u{110000}\"",
        "\"\\u{d800}\"",
        "\"\\u{1234567}\"",
        "\"\\",
        "1__2",
        "1_",
        "1e_2",
        "1.0_n",
        "1e",
        "1e+",
        "1e999",
        "1.2n",
        "18446744073709551616",
        "-9223372036854775809",
        "match x { -1n => 1 }",
        "let",
        "let x",
        "let x =",
        "let if = 1",
        "module",
        "module a\nmodule b",
        "1 2",
        "let x = 1 let y = 2",
        "export let x = 1",
        "export model M for S {}",
        "import x.{}",
        "import x.{a",
        "import x as",
        "fn f(",
        "fn f() ->",
        "fn f() uses",
        "fn f() fails",
        "fn f() {",
        "fn f() { return",
        "class C { x: Int }",
        "class C { construct() {} construct() {} }",
        "class C { destruct() {} destruct() {} }",
        "struct Size(columns)",
        "struct Size(ref columns: Nat)",
        "struct Size(mut columns: Nat)",
        "struct Size(take columns: Nat)",
        "struct Size(columns: Nat) {}",
        "struct Size(columns: Nat)\n{ fn area() {} }",
        "effect E { fn f() {} }",
        "prototype X[T] = 1",
        "prototype X { x }",
        "state S { end }",
        "state S { start A\nA on -> B }",
        "model M for S {}",
        "model M for S { sometime true }",
        "if true",
        "if true {} else",
        "for x values {}",
        "provide E value {}",
        "match x {}",
        "match x { Ok(x) x }",
        "match x { () => }",
        "match x { -true => 1 }",
        "(1",
        "[1,",
        "{\"key\" 1}",
        "set{1",
        "a with { x 1 }",
        "a[",
        "a.",
        "call(x:)",
        "1 = 2",
        "(a, 1) = (2, 3)",
        "[] += [1]",
        "a +",
        "not",
        "spawn",
        "try await",
        "type X = List[",
        "type X = Int{ }",
        "type X = Int{ true",
        "type",
        "type T[",
        "type T Int",
        "type T = (",
        "type T = Int{ true false }",
        "prototype",
        "prototype p =",
        "prototype T x",
        "prototype T { fn x( }",
        "prototype T { fn x() wrong }",
        "prototype T {",
        "effect",
        "effect E",
        "effect E { nope }",
        "effect E { fn x( }",
        "effect E { fn x() wrong }",
        "effect E {",
        "import",
        "import x.nope.if",
        "import x.bad wrong",
        "import x.else",
        "let x: =",
        "repeat",
        "repeat 1",
        "while",
        "while false",
        "for",
        "for x in",
        "for x in xs",
        "scope",
        "provide",
        "provide E =",
        "provide E = x",
        "x =",
        "fn x(a = )",
        "class C { destruct( }",
        "class C { var }",
        "class C { var x }",
        "class C { var x: }",
        "class C { var x: Int = }",
        "state S { start A wrong }",
        "state S { start A\nif }",
        "state S { start A\nA on E -> B wrong }",
        "model",
        "model M",
        "model M for",
        "model M for S",
        "model M for S { always }",
        "model M for S { always true false }",
        "model M for S { always true",
        "if",
        "if true {} else if",
        "let f = fn(",
        "let f = fn() ->",
        "let f = fn()",
        "let x = if",
        "match x { _ => 1 2 }",
        "(1, ,)",
        "{:}",
        "{1:}",
        "{1: 2",
        "call(if: 1)",
        "call[Int](",
        "x with",
        "x with { if: 1 }",
        "x with { x: }",
        "x with { x: 1",
    ] {
        let source = SourceFile::new("broken.pr", text);
        let errors = match parse(&source) {
            Err(errors) => errors,
            Ok(value) => panic!("Accepted malformed input: {text}\n{value:?}"),
        };
        assert!(!errors.is_empty(), "{text}");
        assert!(
            errors.iter().all(|error| error.code.starts_with("P0")),
            "{text}"
        );
        assert!(format(&source).is_err(), "{text}");
    }
}

#[test]
fn truncated_and_finitely_generated_inputs_never_panic() {
    let inputs = [
        "fn f[T](x: List[T]) -> T uses E fails Error { return x[0] }",
        "state S { start A\nA on Move(x: Int) -> B(x)\nB(x) on End if x > 0 -> C(x) }",
        "match x { Ok((a, b)) if a > 0 => { a + b }; Err(_) => 0 }",
        "class C[T] { construct(x: T) {}\nfn get() -> T { x } }",
        "let text = \"🍐\\u{1f350}\\n\"\n/* comment */\nlog(text)",
    ];
    for text in inputs {
        for end in text
            .char_indices()
            .map(|(offset, _)| offset)
            .chain([text.len()])
        {
            let source = SourceFile::new("prefix.pr", &text[..end]);
            let _ = parse(&source);
            let _ = format(&source);
        }
    }
    let atoms = ["0", "a", "true", "\"🍐\"", "()", "[1]"];
    for left in atoms {
        for right in atoms {
            for operator in [
                "+", "-", "*", "/", "%", "**", "==", "<", "and", "or", "implies", "in",
            ] {
                round_trip(&format!("({left}) {operator} ({right})"));
            }
        }
    }
    for text in [
        format!("{}0{}", "(".repeat(150), ")".repeat(150)),
        format!("{}true", "not ".repeat(150)),
        format!(
            "{}Int{}",
            "type T = List[".to_string() + &"List[".repeat(150),
            "]".repeat(151)
        ),
    ] {
        let errors = parse(&SourceFile::new("deep.pr", text)).unwrap_err();
        assert!(errors[0].message.contains("nesting limit"));
    }
    for text in [
        format!("a{}", ".field".repeat(130)),
        format!("1{}", " + 1".repeat(130)),
        format!("{}true{}", "if true {} else ".repeat(40), ""),
    ] {
        assert!(parse(&SourceFile::new("deep.pr", text)).is_err());
    }
    program(&format!("1{}", " + 1".repeat(128)));
}

#[test]
fn readme_and_repository_examples_parse_and_round_trip() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let readme = fs::read_to_string(root.join("README.md")).unwrap();
    let mut count = 0;
    for section in readme.split("```pear\n").skip(1) {
        round_trip(section.split("```").next().unwrap());
        count += 1;
    }
    assert!(count >= 12);
    fn examples(path: &Path, count: &mut usize) {
        for entry in fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                examples(&path, count);
            } else if path.extension().is_some_and(|extension| extension == "pr") {
                let text = fs::read_to_string(&path).unwrap();
                round_trip(&text);
                *count += 1;
            }
        }
    }
    let mut count = 0;
    examples(&root.join("examples"), &mut count);
    assert!(count >= 51);
    let manifest: Value =
        serde_json::from_str(&fs::read_to_string(root.join("examples/expected.json")).unwrap())
            .unwrap();
    for case in manifest["valid"].as_array().unwrap() {
        if let Some(expected) = case["expected"]["formatted_source"].as_str() {
            let text = fs::read_to_string(root.join(case["path"].as_str().unwrap())).unwrap();
            assert_eq!(round_trip(&text), expected);
        }
    }
}
