use pear_checker::{check, check_reusing, load_modules};
use pear_core::{Severity, SourceFile, ast::*, contracts::*, types::*};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

fn unit(text: &str) -> ModuleUnit {
    let source = SourceFile::new("test.pr", text);
    let program = pear_parser::parse(&source)
        .unwrap_or_else(|errors| panic!("parse failed for:\n{text}\n{errors:#?}"));
    ModuleUnit { source, program }
}

fn checked(text: &str) -> CheckedProgram {
    check(unit(text), BTreeMap::new())
}

#[test]
fn function_annotations_preserve_the_call_contract() {
    accepts(
        "fn apply[T,R](value:T, f:fn(T)->R)->R { f(value) }\nfn show(n:Nat)->String {n.to_string()}\nlet s:String=apply(2,show)\nlet inferred=show\nlog(inferred(1))",
    );
    accepts(
        "type Update = fn(mut Nat) -> Unit\nfn inc(mut n:Nat){n+=1}\nfn run(f:Update){var n=0\nf(mut n)}\nrun(inc)",
    );
    accepts(
        "effect Input {fn read()->Nat}\nclass Problem {}\nfn read()->Nat uses Input fails Problem { Input.read() }\nlet f:fn()->Nat uses Input fails Problem = read",
    );
    accepts(
        "type Transform[T] = fn(T)->T\nfn next(n:Nat)->Nat { n+1 }\nlet inc:Transform[Nat]=next\nlog(inc(1))",
    );
    for bad in [
        "fn f(n:Nat)->Nat { n }\nlet g:fn(String)->Nat=f",
        "fn f(mut n:Nat){n+=1}\nlet g:fn(Nat)->Unit=f",
        "effect Input {fn read()->Nat}\nfn f()->Nat uses Input {Input.read()}\nlet g:fn()->Nat=f",
        "class Problem {}\nfn f()->Nat fails Problem { 1 }\nlet g:fn()->Nat=f",
        "class Owner {destruct() {}}\nfn escape()->fn()->Unit {let value=Owner()\nfn()->Unit {log(value)}}",
    ] {
        rejects(bad, "P101");
    }
}

#[test]
fn bundled_standard_modules_are_checked_source_with_canonical_prototypes() {
    let text = "import std.files\nimport std.maths\nimport std.net\nimport std.data\nimport std.temporal\nimport std.concurrency\nimport std.crypto\nimport std.cli\nimport std.native\nimport std.process\nimport std.testing\nimport std.regex\nimport std.terminal\nimport std.desktop\nimport std.ui\nimport std.gpu\nimport std.env\nimport std.secret\nimport std.json\nimport std.builder\nimport std.stream\nlog(\"pear\".replace(\"p\", \"b\"))";
    let entry = unit(text);
    let modules = load_modules(&entry, &[]).unwrap();
    assert_eq!(modules.len(), pear_runtime::standard_sources().len());
    for (name, source) in pear_runtime::standard_sources() {
        assert_eq!(modules[*name].source.text, *source);
    }
    let result = check(entry, modules);
    assert!(result.is_ok(), "{:#?}", result.diagnostics);
    assert_eq!(
        result.modules["std.prelude"].source.path,
        "stdlib/prelude.pr"
    );
    assert_eq!(
        result.modules["std.maths"].source.path,
        "stdlib/std/maths.pr"
    );
    assert_eq!(
        result.functions["String.replace"].parameters[0].name,
        "self"
    );
    assert!(
        result.dependencies["body:String.replace"]
            .contains("body:pear.runtime.string.replace_first")
    );
    assert!(result.dependencies["body:std.data.bytes"].contains("body:String.bytes"));
    assert_eq!(
        result.functions["std.files.read"].uses,
        BTreeSet::from(["std.files.Files".into()])
    );
    assert_eq!(
        result.functions["std.files.read"].fails,
        vec![Type::named("std.files.FileError")]
    );
    assert_eq!(
        result.fields["std.files.FileError"]["message"],
        Type::String
    );
    assert_eq!(
        result.functions["std.net.tcp_connect"].returns,
        Type::named("std.net.Socket")
    );
    assert_eq!(
        result.functions["std.concurrency.lock"].returns,
        Type::named("std.concurrency.Lock")
    );
    assert!(result.linear_types.contains(&Type::named("std.net.Socket")));
    assert!(
        result
            .linear_types
            .contains(&Type::named("std.desktop.Window"))
    );
    assert!(
        result
            .linear_types
            .contains(&Type::named("std.regex.Regex"))
    );
    assert!(
        result
            .linear_types
            .contains(&Type::named("std.concurrency.Lock"))
    );
    accepts(
        "import std.data as data\nlet error=data.RefinementError(\"invalid\")\nlog(error.message)",
    );
    accepts(
        "import std.prelude as text\nlog(text.string_replace_first(self:\"pear\",search:\"p\",replacement:\"b\"))\nlog(std.prelude.string_replace_first(\"pear\",\"p\",\"b\"))\nlog(string_replace_first(self:\"pear\",search:\"p\",replacement:\"b\"))",
    );
}

#[test]
fn macro_slots_accept_literals_not_executable_arguments() {
    accepts(
        r#"
macro info.label(text: String, flag: Bool, number: Int, port: Nat) on function {
  fn describe_$target() -> String { $text + $name + "$target" }
  fn enabled_$target() -> Bool { $flag }
  fn number_$target() -> Int { $number }
  fn port_$target() -> Nat { $port }
}
@info.label("\"); log(\"not code", true, -1, 8080n)
fn serve() {}
log(describe_serve())
log(enabled_serve())
log(number_serve())
log(port_serve())
"#,
    );
    for source in [
        "@missing fn main() {}",
        "macro get on function { fn x() { log($missing) } }",
        "macro get on method { fn x() { log($members(tag)) } }",
        "annotation tag(a: String) on class\n@tag(log(1)) class C {}",
        "annotation tag(a: String) on class\n@tag(a: \"a\") class C {}",
        "annotation tag(a: Nat) on field\nclass C { @tag(-1) var x: Int = 0 }",
        "annotation bad(target: String) on class",
        "annotation bad(mut value: String) on class",
        "annotation bad(value: String = log(1)) on class",
        "annotation bad(value: String = \"\", n: Nat) on class",
        "annotation bad(x: Float) on class",
        "annotation bad(x: Int, x: Nat) on class",
        "annotation bad on field\n@bad class C {}",
        "annotation bad on class\n@bad @bad class C {}",
        "@test fn missing_import() {}",
        "annotation tag on class\nannotation tag on function",
        "macro m on class { fn f() { log($values(tag, key)) } }\n@m class C {}",
        "annotation tag on field\nmacro m on class { fn f() { log($values(tag, missing)) } }",
        "annotation tag on method\nmacro m on class { fn f() { $each(tag) { log($value(missing)) } } }",
        "annotation tag on method\nmacro m on class { fn f() { $each(tag) { log($members(tag)) } } }",
    ] {
        rejects(source, "P070");
    }
    for source in [
        "@test fn bad(n: Nat) {}",
        "@test fn bad() -> Bool { true }",
        "@test fn bad[T]() {}",
        "@test class C {}",
        "@test(1) fn bad() {}",
        "@test(\"\") fn bad() {}",
        "@test(\"a\", \"b\") fn bad() {}",
    ] {
        rejects(&format!("import std.testing.{{test}}\n{source}"), "P070");
    }
}

#[test]
fn member_queries_use_the_defining_module_and_preserve_source_order_and_defaults() {
    let forms = unit(
        r#"module forms
export annotation label(id: Nat = 3) on field
export macro columns on class {
  fn ids() -> List[Nat] { $values(label, id) }
  fn names() -> List[String] { $members(label) }
  fn display() { $each(label) { log($value(id)); log(self.$member) } }
}"#,
    );
    let entry = unit(
        r#"import forms
annotation label on field
@forms.columns
class Record {
  @forms.label(7) let z: String = "first"
  @label let hidden: String = "private"
  @forms.label let a: String = "last"
}
Record().display()"#,
    );
    let result = check(entry, BTreeMap::from([("forms".into(), forms)]));
    assert!(result.is_ok(), "{:#?}", result.diagnostics);
    let source = &result.entry.program.annotations[0]
        .expansion
        .as_ref()
        .unwrap()
        .source;
    assert!(
        source.contains("[7n, 3n]") && source.contains(r#"["z", "a"]"#),
        "{source}"
    );
    assert!(!source.contains("hidden"));
    assert!(source.find("self.z").unwrap() < source.find("self.a").unwrap());
}

#[test]
fn generated_functions_do_not_override_names_or_escape_checks() {
    rejects(
        "macro m on function { fn log(s: String) {} }\n@m fn f() {}\nlog(\"hi\")",
        "P112",
    );
    rejects(
        "macro m on function { fn datetime_now() {} }\n@m fn f() {}",
        "P112",
    );
    rejects("import std.testing.{test, test}", "P112");
    rejects(
        "import std.testing as t\nimport std.cli as t\n@t.test fn example() {}",
        "P112",
    );
    rejects(
        "import std.testing.{test}\nannotation test on class\n@test class T {}",
        "P112",
    );
    rejects(
        "macro m on class { fn value() -> Int { 3 } }\n@m class C { construct(value: Int) {} }",
        "P112",
    );
    rejects(
        "macro m on function { fn copy(s: String) -> String { s } }\n@m fn f() {}",
        "P203",
    );
    rejects(
        "effect E { fn read() -> Int }\nmacro m on function { export fn read() -> Int { E.read() } }\n@m fn f() {}",
        "P301",
    );
    rejects(
        "macro m(text: String) on function { fn $text() {} }\n@m(\"not_an_identifier\") fn f() {}",
        "P002",
    );
    rejects(
        "macro m on function { fn extra() {} }\n@m fn f() {}\nfn extra() {}",
        "P112",
    );
    rejects(
        "macro m on function { fn extra() { log(pear.runtime.net.get(\"x\")) } }\n@m fn f() {}",
        "P111",
    );
    let result = checked("macro m on function { fn extra() -> Bool { 5 } }\n@m fn f() {}");
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.span.start.line == 2 && d.notes.iter().any(|n| n.contains("@m")))
    );
    let module = unit("module tools\nmacro private on function { fn extra() {} }");
    let result = check(
        unit("import tools as t\n@t.private fn f() {}"),
        BTreeMap::from([("tools".into(), module)]),
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message.contains("private"))
    );
}

#[test]
fn macro_output_has_a_per_module_budget() {
    let sites = format!(
        "annotation tag on class\n{}class T {{}}",
        "@tag ".repeat(4097)
    );
    assert!(
        checked(&sites)
            .diagnostics
            .iter()
            .any(|d| d.code == "P070" && d.message.contains("4096"))
    );
    let text = "x".repeat(270_000);
    let source = format!(
        "macro m(s: String) on function {{ fn show_$target() {{ log($s); log($s) }} }}\n@m(\"{text}\") fn a() {{}}\n@m(\"{text}\") fn b() {{}}"
    );
    let result = checked(&source);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == "P070" && d.span.start.line == 3 && d.message.contains("1 MiB"))
    );
    let defaults = format!(
        "annotation note(text: String = \"{text}\") on function\n@note fn a() {{}}\n@note fn b() {{}}\n@note fn c() {{}}\n@note fn d() {{}}"
    );
    assert!(
        checked(&defaults)
            .diagnostics
            .iter()
            .any(|d| d.span.start.line == 5 && d.message.contains("defaults"))
    );
}

#[test]
fn assertions_cannot_disappear_before_the_end_of_a_test_or_in_a_loop() {
    for body in [
        "assert(false); log(1)",
        "let ignored = assert(false)",
        "let _ = assert(false)",
        "repeat 1 { assert(false) }",
        "if true { assert(false) }",
        "log(assert(false))",
        "let outcome = assert(false); log(outcome)",
        "var outcome = assert(false); outcome = assert(true); try outcome",
        "var outcome = assert(true); try outcome; outcome = assert(false)",
        "let outcome = assert(false); if false { try outcome }",
        "let outcome = assert(false); if true { return }; try outcome",
        "repeat 2 { let outcome = assert(false); if true { break }; try outcome }",
        "var r = assert(true); try r; repeat 2 { r = assert(false) }; try r",
        "let outcome = assert(false); if true { let outcome = assert(true); try outcome }",
        "let unused = fn() { let outcome = assert(false); log(outcome) }",
    ] {
        rejects(
            &format!("import std.testing.{{assert, test}}\n@test fn failing() {{ {body} }}"),
            "P302",
        );
    }
    rejects(
        "import std.testing.{assert}\nlet ignored = assert(false)",
        "P302",
    );
    rejects(
        "import std.testing.{assert, test}\nfn hidden() { assert(false) }\n@test fn check() { hidden(); log(1) }",
        "P302",
    );
    accepts("import std.testing.{assert, test}\n@test fn passing() { try assert(true); log(1) }");
    accepts(
        r#"import std.testing.{assert, test}
fn forward() { let outcome = assert(true); return outcome }
@test fn passing() {
  var outcome = forward()
  if true { try outcome } else { try outcome }
  outcome = assert(false)
  match outcome { Ok(done) => log("ok"), Err(error) => log(error.message) }
}
@test fn implicit() { let outcome = assert(true); outcome }
@test fn once() { let outcome = assert(true); repeat 1 { try outcome } }
"#,
    );
    accepts("let other = \"not a number\".to_int(); log(other)");
}

#[test]
fn beginner_primitive_prototypes_have_checked_receivers_and_errors() {
    let result = accepts(
        "import std.data.{DataError}\nlet small:Int=-5\nlog(small.is_odd())\nlog(try small.clamp(-2,2))\nlog(small.to_string())\nlog(try Int.to_nat(5))\nlet convert=Nat.to_int\nlog(try convert(5))\nlog(Bool.negated(false))\nlog(true.to_string())\nlog(\"é🍐\".length())\nlog(try \"a,,b,\".split(\",\"))\nlog(try \"pear\".repeated(0))\nlog(try \"42\".to_int())",
    );
    for (name, receiver) in [
        ("Int.is_negative", Type::Int),
        ("Nat.to_int", Type::Nat),
        ("Bool.negated", Type::Bool),
        ("String.split", Type::String),
    ] {
        assert_eq!(result.functions[name].parameters[0].ty, receiver);
    }
    assert_eq!(
        result.functions["Int.clamp"].fails,
        vec![Type::named("std.maths.MathError")]
    );
    assert_eq!(
        result.functions["String.to_bool"].fails,
        vec![Type::named("std.data.DataError")]
    );
    rejects("fn bad() {let n:Nat=1\nn.clamp(-1,4)}", "P101");
    rejects(
        "export fn bad(text:String)->Nat {try text.to_nat()}",
        "P302",
    );
}

#[test]
fn standard_contract_diagnostics_name_the_callee_and_user_declaration() {
    let result = checked("import std.maths\nlog(maths.abs(\"pear\"))");
    assert!(result.diagnostics.iter().any(|error| error.message ==
        "`std.maths.abs` requires T to be Numeric; found String."));
    let result = checked("fn size[Collection](value:Collection)->Nat {len(value)}\nlog(size(2))");
    assert!(result.diagnostics.iter().any(|error| error.message
        == "`__main__.size` requires a supported collection or string; found Nat."));
    let result =
        checked("prototype String {fn replace(search:String,replacement:String)->String {\"x\"}}");
    let duplicate = result
        .diagnostics
        .iter()
        .find(|error| error.code == "P112")
        .unwrap();
    assert_eq!(duplicate.span.file, "test.pr");
    assert!(
        duplicate
            .notes
            .iter()
            .any(|note| note.contains("std.prelude"))
    );
}
#[test]
fn embedded_sources_override_search_paths_without_granting_primitive_access() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.groundwork/tmp/source-stdlib-search");
    fs::create_dir_all(root.join("std")).unwrap();
    fs::write(
        root.join("std/maths.pr"),
        "module std.maths\nexport fn abs(value:String)->String {value}",
    )
    .unwrap();
    let entry = unit("import std.maths\nlog(maths.abs(-2))");
    let modules = load_modules(&entry, &[root.clone()]).unwrap();
    assert_eq!(modules["std.maths"].source.path, "stdlib/std/maths.pr");
    assert!(check(entry, modules).is_ok());
    fs::remove_dir_all(root).unwrap();
    for text in [
        "#runtime.bindings.net as runtime",
        "#runtime.bindings.desktop",
        "#runtime.bindings.terminal",
        "module std.net\n#runtime.bindings.net",
        "import pear.runtime.maths as native\nnative.abs(\"bad\")",
        "import pear.runtime\nlog(1)",
        "log(pear.runtime.maths.abs(-2))",
        "fn work(value:pear.runtime.concurrency.Callback[Int]) {}",
        "module std.maths\nimport pear.runtime.maths as native\nexport fn abs(value:String)->String {native.abs(value)}",
        "module pear.runtime.maths\nexport fn forged()->Int {1}",
    ] {
        rejects(text, "P111");
    }
    for text in [
        "#runtime.bindings.maths as runtime\nimport std.maths",
        "import pear.runtime.string",
        "import pear.runtime.maths\nimport std.maths",
        "import std.maths\nimport pear.runtime.maths",
    ] {
        assert!(
            load_modules(&unit(text), &[])
                .unwrap_err()
                .iter()
                .any(|error| error.code == "P111")
        );
    }
    let forged = unit("module std.maths\nexport fn abs[T](value:T)->T {value}");
    let result = check(
        unit("import std.maths"),
        BTreeMap::from([("std.maths".into(), forged)]),
    );
    assert!(result.diagnostics.iter().any(|error| error.code == "P111"));
}

#[test]
fn prelude_classes_and_factories_are_implicit_but_locally_shadowable() {
    let result = accepts(
        "let day:DateTime=try datetime_utc(2024,2,29)\nlog(day.to_unix_milliseconds())\nlet parsed=try datetime(\"1970-01-01T00:00:00Z\")\nlog(parsed.to_unix_milliseconds())\nlet from_unix=datetime_from_unix_milliseconds\nlet value=try from_unix(0)\nlet clock=datetime_now",
    );
    assert!(
        result
            .symbols
            .values()
            .any(|name| name == "std.prelude.datetime_now")
    );
    assert!(
        result
            .symbols
            .values()
            .any(|name| name == "std.prelude.datetime_from_unix_milliseconds")
    );
    accepts(
        "fn datetime_utc(year:Int,month:Int,day:Int)->Int {year+month+day}\nlet total:Int=datetime_utc(1,2,3)\nlog(total)",
    );
    accepts(
        "class DateTime {construct(value:Int) {}\nfn to_string()->String {\"local\"}}\nlog(DateTime(1).to_string())",
    );
    let shadowed = accepts("let DateTime=true\nlog(DateTime.to_string())");
    let StmtKind::Expression(Expr {
        kind: ExprKind::Call { arguments, .. },
        ..
    }) = &shadowed.entry.program.statements[1].kind
    else {
        panic!("log call")
    };
    let ExprKind::Call { callee, .. } = &arguments[0].value.kind else {
        panic!("method call")
    };
    assert_eq!(shadowed.symbols[&callee.id], "Bool.to_string");
    let imported = check(
        unit("import tools.{datetime}\nlet result:Int=datetime(7)"),
        BTreeMap::from([(
            "tools".into(),
            unit("module tools\nexport fn datetime(value:Int)->Int {value}"),
        )]),
    );
    assert!(imported.is_ok(), "{:#?}", imported.diagnostics);
    accepts(
        "import std.prelude.{DateTime,datetime}\nlet value:DateTime=try datetime(\"1970-01-01T00:00:00Z\")",
    );
    rejects(
        "import std.prelude.{datetime}\nimport std.prelude.{datetime}",
        "P112",
    );
    rejects("let helper=datetime_shift", "P100");
    rejects("let helper=std.prelude.datetime_shift", "P111");
    rejects("var value=DateTime(0)\nvalue.unix_milliseconds=1", "P202");
}

#[test]
fn source_wrapper_bounds_follow_renamed_generics_aliases_and_collection_shapes() {
    let definitions = "import std.maths.{abs,min}\nimport std.data.{sort,contains,get,DataError}\nfn magnitude[Number](value:Number)->Number {abs(value)}\nfn ordered[Element](values:List[Element])->List[Element] {sort(values)}\nfn member[Key,Collection](key:Key,collection:Collection)->Bool {contains(collection,key)}\nfn size[Collection](values:Collection)->Nat {len(values)}\nfn pair[Value](items:Map[String,Tuple[Value,Value]])->Tuple[Value,Value] fails DataError {try get(items,\"value\")}\n";
    let result = accepts(&format!(
        "{definitions}let mag=magnitude\nlog(mag(-4))\nlog(ordered([3,1]))\nlog(member(collection:[1,2],key:2))\nlog(size(\"pear\"))\nlog(try pair({{\"value\":(1,2)}}))"
    ));
    assert!(
        result.functions["__main__.magnitude"]
            .call_contracts
            .contains("$bound:Numeric:Number")
    );
    assert!(
        result.functions["__main__.ordered"]
            .call_contracts
            .contains("$bound:Copyable:Element")
    );
    for call in [
        "let mag=magnitude\nlog(mag(\"bad\"))",
        "log(ordered([true,false]))",
        "log(member(collection:[1,2],key:\"bad\"))",
        "log(size(2))",
        "class Owner { destruct() {} }\nlog(try pair({\"value\":(Owner(),Owner())}))",
    ] {
        rejects(&format!("{definitions}{call}"), "P101");
    }
    for text in [
        "fn wrong[T](value:T)->T {\"bad\"}",
        "fn wrong[A,B](take value:A)->B {value}",
        "import std.data.{contains}\nfn wrong[A,B](values:List[A],key:B)->Bool {contains(values,key)}",
        "import std.data.{contains}\nfn wrong[T](values:T)->Bool {contains(values,\"key\")}",
        "import std.maths.{abs}\nfn wrong[T](value:T) {let callback=fn() {abs(value)}}",
    ] {
        rejects(text, "P101");
    }
}

#[test]
fn only_transparent_task_wrappers_transfer_the_callers_group_contract() {
    let definitions = "import std.concurrency as tasks\nfn launch[Value](callback:tasks.Callback[Value])->Task[Value] fails tasks.ConcurrencyError {return try tasks.thread(callback)}\nfn wait[Value](handle:Task[Value])->Value fails tasks.ConcurrencyError {try tasks.join(handle)}\n";
    let result = accepts(&format!(
        "{definitions}let start_task=launch\nscope {{let handle=try start_task(fn()->Int {{7}})\nlog(try wait(handle))}}"
    ));
    assert!(
        result.functions["__main__.launch"]
            .call_contracts
            .contains("pear.runtime.concurrency.thread")
    );
    rejects(&format!("{definitions}try launch(fn()->Int {{7}})"), "P205");
    rejects(
        "import std.concurrency as tasks\nfn bad[T](callback:tasks.Callback[T])->Task[T] fails tasks.ConcurrencyError {log(1)\ntry tasks.thread(callback)}",
        "P205",
    );
    rejects(
        "import std.concurrency as tasks\nfn bad()->Task[Int] fails tasks.ConcurrencyError {scope {return try tasks.thread(fn()->Int {7})}}",
        "P206",
    );
}

#[test]
fn removing_a_standard_dependency_does_not_leave_cached_callable_definitions() {
    let previous = accepts("import std.files\nlet reader=files.read");
    let result = check_reusing(
        unit("let reader=std.files.read"),
        BTreeMap::new(),
        &previous,
        &BTreeSet::new(),
    );
    assert!(result.diagnostics.iter().any(|error| error.code == "P100"));
    assert!(!result.functions.contains_key("std.files.read"));
}

fn accepts(text: &str) -> CheckedProgram {
    let result = checked(text);
    assert!(
        result.is_ok(),
        "unexpected diagnostics for:\n{text}\n{:#?}",
        result.diagnostics
    );
    result
}

fn rejects(text: &str, code: &str) {
    let result = checked(text);
    assert!(
        result.diagnostics.iter().any(|error| error.code == code),
        "missing {code} for:\n{text}\n{:#?}",
        result.diagnostics
    );
}

const IMAGE: &str = "class Image { construct(width: Nat) {} }\nfn read(ref image: Image) -> Nat { image.width }\nfn write(mut image: Image) { image.width = 5 }\nfn consume(take image: Image) {}\n";

#[test]
fn list_removal_requires_the_element_loan_to_end() {
    let start = "import std.data as data\nvar items = [\"one\", \"two\"]\nlet loan = items[1]";
    accepts(&format!("{start}\nlog(loan)\ndata.remove(mut items, 1)"));
    rejects(
        &format!("{start}\ndata.remove(mut items, 1)\nlog(loan)"),
        "P204",
    );
}

#[test]
fn named_defaults_cannot_replace_required_arguments() {
    let signature =
        "fn greet(name: String, prefix: String = \"Hello\") -> String { prefix + name }\n";
    accepts(&format!("{signature}greet(name: \"Ada\")"));
    let result = checked(&format!("{signature}greet(prefix: \"Hi\")"));
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == "P101" && d.message == "Missing required parameter `name`.")
    );
}

#[test]
fn proposal_conformance_sources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(root.join("examples/expected.json")).unwrap())
            .unwrap();
    let mut failures = vec![];
    for section in ["valid", "errors"] {
        for case in manifest[section].as_array().unwrap() {
            let path = case["path"].as_str().unwrap();
            let source = SourceFile::new(path, fs::read_to_string(root.join(path)).unwrap());
            let program =
                pear_parser::parse(&source).unwrap_or_else(|errors| panic!("{path}: {errors:#?}"));
            let entry = ModuleUnit { source, program };
            let modules = load_modules(&entry, &[root.join("examples/modules")]).unwrap();
            let result = check(entry, modules);
            let semantic_error = section == "errors"
                && case["phase"] == "check"
                && !case["expected"]["diagnostics"]
                    .as_array()
                    .unwrap()
                    .is_empty();
            if result.is_ok() == semantic_error {
                failures.push(format!(
                    "{path}: expected semantic error={semantic_error}: {:#?}",
                    result.diagnostics
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn preserves_original_ast_ids_and_canonical_calls() {
    let input = unit("fn twice(n: Nat) -> Nat { n + n }\nlog(twice(2))");
    let ast = input.program.clone();
    let output = check(input, BTreeMap::new());
    assert_eq!(output.entry.program, ast);
    assert!(output.symbols.values().any(|name| name == "__main__.twice"));
    assert_eq!(output.functions["__main__.twice"].returns, Type::Nat);
    assert!(!output.types.is_empty());
}

#[test]
fn lexical_bindings_tuple_updates_and_control_flow() {
    accepts(
        "var (a,b) = (0,1)\n(a,b) = (b,a+b)\nif true { let a=5\nlog(a) } else { log(b) }\nrepeat 2 { a += 1 }\nwhile a < 5 { a += 1\nif a == 4 { continue }\nbreak }\nfor n in [1,2] { log(n) }\nlog(a)",
    );
    accepts("for byte in \"é\".bytes() { let n: Nat = byte\nlog(n) }");
    accepts("for (key, value) in {\"a\": -1} { let k: String = key\nlet v: Int = value }");
    rejects(
        "for byte in \"é\".bytes() { let text: String = byte }",
        "P101",
    );
    rejects("for byte in \"é\".bytes() { byte += 1 }", "P200");
    rejects("for digit in 12 { log(digit) }", "P101");
    rejects("let x=1\nx=2", "P200");
    rejects("if true { let x=1 }\nlog(x)", "P100");
    rejects("break", "P102");
    rejects("continue", "P102");
    rejects("var (a,b) = (1,2)\n(a,b) = (3,)", "P101");
    rejects("fn f() -> Nat { if true { return 1 } }", "P101");
}

#[test]
fn numeric_ranges_checked_arithmetic_and_operators() {
    accepts(
        "let a: Int = -9223372036854775808\nlet b: Nat = 18446744073709551615\nlet f: Float = 1.5\nlog(not false and true or false)\nlog(1 < 2 <= 3)\nlog(\"a\" + \"b\")\nlog(1 in [1,2])",
    );
    rejects("let a: Nat = -1", "P101");
    rejects("let a: Int = 18446744073709551615", "P101");
    rejects("log(18446744073709551615 + 1)", "P105");
    rejects("log(1 / 0)", "P105");
    rejects("log(true + false)", "P101");
    rejects("log(1 in 2)", "P101");
}

#[test]
fn collections_generics_defaults_labels_and_closures() {
    accepts(
        "fn identity[T](take value: T) -> T { value }\nlet n=identity(take 5)\nvar values: List[Nat]=[1,2]\nvalues[0]=3\nlet m={\"a\":1}\nlog(m[\"a\"])\nlet s=set{1,2}\nlog(2 in s)\nlet f=fn(x: Nat) -> Nat { x+1 }\nlog(f(2))",
    );
    accepts("fn sum(a: Nat, b: Nat = 2) -> Nat { a+b }\nlog(sum(1))\nlog(sum(b: 3, a: 1))");
    rejects("let a: List[Nat]=[\"x\"]", "P101");
    rejects("log([1,\"x\"])", "P101");
    rejects("let a=1\nlog(a())", "P101");
    rejects("fn f(x: Nat) {}\nf(1,2)", "P101");
}

#[test]
fn fresh_collection_literals_use_their_expected_member_types() {
    let result = accepts(
        "let xs:List[Int]=[1,2]\nlet mixed:List[Int]=[1,-2]\nlet nested:List[List[Int]]=[[1],[-2]]\nlet unique:Set[Int]=set{1,-2}\nlet mapping:Map[Int,String]={1:\"a\",-2:\"b\"}\nlet pair:(Int,Float)=(1,2)\nlet empty:List[Int]=[]\nfn values()->List[Int] {[1,-2]}\nfn first(xs:List[Int])->Int {xs[0]}\nlog(first([1,-2]))",
    );
    let StmtKind::Binding { value, .. } = &result.entry.program.statements[0].kind else {
        panic!()
    };
    assert_eq!(
        result.types[&value.id],
        Type::Named("List".into(), vec![Type::Int])
    );
    let ExprKind::List(items) = &value.kind else {
        panic!()
    };
    assert!(items.iter().all(|item| result.types[&item.id] == Type::Int));
    accepts(
        "type Score=Int{0<=self<=100}\nlet scores:List[Score]=[0,100]\nlet tuples:List[(Int,String)]=[(1,\"a\"),(-2,\"b\")]",
    );
    for source in [
        "var xs:List[Nat]=[1,2]\nlet ys:List[Int]=xs",
        "var xs:List[Nat]=[1,2]\nfn change(mut ys:List[Int]) {ys[0]=-1}\nchange(mut xs)",
        "let n:Nat=1\nlet xs:List[Int]=[n]",
        "let xs:List[Int]=[18446744073709551615]",
        "let xs:List[Nat]=[-1]",
        "let xs:List[Int]=[1,\"bad\"]",
        "log([1,\"bad\"])",
    ] {
        rejects(source, "P101");
    }
    rejects(
        "type Score=Int{0<=self<=100}\nlet scores:List[Score]=[99,101]",
        "P104",
    );
}

#[test]
fn explicit_string_copy_or_transfer_can_return_owned_text() {
    accepts(
        "fn echo(s:String)->String {s+\"\"}\nfn own(take s:String)->String {s}\nlet word=\"Anjou\"\nlet copy=echo(word)\nlet moved=own(take word)\nlog(copy)\nlog(moved)",
    );
    rejects("fn echo(s:String)->String {s}", "P203");
}

#[test]
fn generic_classes_and_type_aliases() {
    accepts(
        "type Values[T]=List[T]\nclass Box[T] { construct(value: T) {} }\nlet b=Box(4)\nlet xs: Values[Nat]=[b.value]\nlog(xs[0])",
    );
    rejects("type Broken=Missing", "P100");
    rejects("type A=B\ntype B=A\nfn f(x:A) {}", "P101");
    rejects("let x: List[Nat,Int]=[]", "P101");
}

#[test]
fn struct_values_copy_across_bindings_calls_and_modules() {
    let library = unit(
        "module rooms
         export struct Size(columns: Nat, rows: Nat = columns)
         export prototype Size { fn seats() -> Nat { columns * self.rows } }",
    );
    let entry = unit(
        "import rooms as r
         import rooms.{Size}
         type Dimensions = r.Size
         fn copy(size: Dimensions) -> Size { size }
         fn replace(mut target: Size) { target = Size(8) }
         var room = r.Size(6)
         let original = room
         room = room with {rows: 5}
         replace(mut room)
         let constructor = Size
         let same: Bool = copy(room) == constructor(rows: 5, columns: 6)
         let seats: Nat = original.seats()
         class Plan { construct(size: Size) {} }
         let plan = Plan(original)
         let snapshot = plan.size
         plan.size = room
         log(snapshot.seats())",
    );
    let result = check(entry, BTreeMap::from([("rooms".into(), library)]));
    assert!(result.is_ok(), "{:#?}", result.diagnostics);
    assert_eq!(
        result.fields["__main__.Plan"]["size"],
        Type::named("rooms.Size")
    );
    assert_eq!(
        result.functions["rooms.Size.seats"].parameters[0].mode,
        Ownership::Ref
    );
}

#[test]
fn struct_fields_require_finite_immutable_values() {
    accepts(
        "type Count = Nat{self > 0}
         struct Plan(label: String, data: Bytes, size: Size, range: (Count, Count))
         struct Size(columns: Count, rows: Count = 1)
         struct Choice(value: Result[Size, String], label: Option[String])
         let plan = Plan(\"A\", \"A\".bytes(), Size(6), (1, 4))
         let next = plan with {size: plan.size with {rows: 2}}
         log(next.size.columns)",
    );
    for source in [
        "class Cell { construct(value: Nat) {} }\nstruct Row(cell: Cell)",
        "class Owner { destruct() {} }\nstruct Row(data: (Nat, Owner))",
        "import std.net.{Socket}\ntype Handle = Socket\nstruct Connection(handle: Handle)",
        "type Rows[T] = List[T]\nstruct Plan(rows: Rows[Nat])",
        "struct Job(callback: fn() -> Nat)",
        "struct Job(task: Task[Nat])",
        "struct Loop(next: Loop)",
        "type Next = B\nstruct A(next: Option[Next])\nstruct B(value: (Nat, A))",
        "type Recursive = Recursive{self == self}\nstruct Holder(value: Recursive)",
        "type Part = (Nat, Part){true}\nstruct Holder(value: Part)",
    ] {
        rejects(source, "P203");
    }
    let mut chain = String::from("struct S000(value: Nat)\n");
    for i in 1..=100 {
        chain.push_str(&format!("struct S{i:03}(value: S{:03})\n", i - 1));
    }
    rejects(&chain, "P203");
}

#[test]
fn struct_projections_cannot_be_modified_or_taken() {
    let setup = "struct Size(n: Nat)
                 type Dimensions = Size
                 struct Plan(size: Dimensions, bounds: (Nat, Nat))
                 fn bump(mut n: Nat) -> Nat { n += 1\nn }
                 fn consume(take n: Nat) {}
                 fn reset(mut size: Size) { size = Size(2) }
                 var plan = Plan(Size(1), (2, 3))\n";
    for change in [
        "plan.size = Size(2)",
        "plan.size.n += 1",
        "plan.bounds[0] = 4",
        "bump(mut plan.size.n)",
        "consume(take plan.size.n)",
        "reset(mut plan.size)",
        "let fixed = plan.size\nreset(mut fixed)",
        "prototype Dimensions { fn change() { n = 3 } }",
        "prototype Size { fn change() { self = Size(2) } }",
        "prototype Plan { fn change() { bump(mut size.n) } }",
        "struct Range(first: Nat, last: Nat = bump(mut first))",
    ] {
        rejects(&format!("{setup}{change}"), "P202");
    }
}

#[test]
fn struct_construction_preserves_type_and_effect_checks() {
    for (source, code) in [
        (
            "struct A(n: Nat)\nstruct B(n: Nat)\nlog(A(1) == B(1))",
            "P101",
        ),
        ("struct A(n: Nat = \"wrong\")", "P101"),
        ("struct A(n: Nat, m: Nat = 2)\nlet a = A(m: 3)", "P101"),
        ("struct A(n: Nat, n: Nat)", "P112"),
        ("struct A(self: Nat)", "P112"),
        (
            "struct A(n: Nat)\nprototype A { fn change(mut self: A) { self = A(2) } }",
            "P112",
        ),
        ("type Count = Nat{self > 0}\nstruct A(n: Count = 0)", "P104"),
        (
            "effect Input { fn read() -> Nat }\nexport struct A(n: Nat = Input.read())",
            "P301",
        ),
    ] {
        rejects(source, code);
    }
}

#[test]
fn borrow_last_use_aliases_and_read_only_fields() {
    accepts(&format!(
        "{IMAGE}var image=Image(1)\nlet alias=image\nlog(read(alias))\nwrite(mut image)\nconsume(take image)"
    ));
    rejects(
        &format!("{IMAGE}var image=Image(1)\nlet alias=image\nwrite(mut image)\nlog(read(alias))"),
        "P204",
    );
    rejects(
        &format!("{IMAGE}var image=Image(1)\nlet alias=image\nalias.width=2"),
        "P202",
    );
    rejects(
        &format!("{IMAGE}fn bad(ref image: Image) {{ image.width=2 }}"),
        "P202",
    );
    rejects(
        &format!("{IMAGE}var image=Image(1)\nconsume(take image)\nlog(read(image))"),
        "P201",
    );
}

#[test]
fn call_aliases_and_nested_argument_evaluation() {
    rejects(
        &format!("{IMAGE}fn pair(mut a:Image, b:Image) {{}}\nvar x=Image(1)\npair(mut x,x)"),
        "P204",
    );
    rejects(
        &format!("{IMAGE}fn pair(a:Image, mut b:Image) {{}}\nvar x=Image(1)\npair(x,mut x)"),
        "P204",
    );
    accepts(&format!(
        "{IMAGE}fn pair(a:Image,b:Image) {{}}\nlet x=Image(1)\npair(x,x)\nwrite(mut x)"
    ));
    rejects(&format!("{IMAGE}var x=Image(1)\nwrite(x)"), "P202");
    rejects(&format!("{IMAGE}var x=Image(1)\nread(take x)"), "P202");
}

#[test]
fn branch_ownership_joins_and_reinitialization() {
    rejects(
        &format!("{IMAGE}var x=Image(1)\nif true {{ consume(take x) }}\nread(x)"),
        "P201",
    );
    accepts(&format!(
        "{IMAGE}fn f(flag:Bool) {{ var x=Image(1)\nif flag {{ consume(take x)\nreturn }}\nlog(read(x)) }}"
    ));
    accepts(&format!(
        "{IMAGE}var x=Image(1)\nconsume(take x)\nif true {{ x=Image(2) }} else {{ x=Image(3) }}\nread(x)"
    ));
    rejects(
        &format!("{IMAGE}var x=Image(1)\nrepeat 2 {{ consume(take x) }}"),
        "P201",
    );
    accepts(&format!(
        "{IMAGE}var x=Image(1)\nrepeat 2 {{ consume(take x)\nx=Image(2) }}\nread(x)"
    ));
}

#[test]
fn frozen_nested_fields_and_disjoint_copies() {
    let classes =
        "class Inner { construct(n:Nat) {} }\nclass Outer { construct(inner:Inner) {} }\n";
    accepts(&format!(
        "{classes}prototype base=Outer(Inner(1))\nlet copy=base with {{}}\ncopy.inner.n=3\nlog(base.inner.n)"
    ));
    rejects(
        &format!("{classes}prototype base=Outer(Inner(1))\nbase.inner.n=3"),
        "P202",
    );
    rejects("class C { let n:Nat=1 }\nlet c=C()\nc.n=2", "P202");
}

#[test]
fn references_cannot_escape_or_take_the_owner() {
    rejects(
        &format!("{IMAGE}fn escape(ref x:Image) -> Image {{ x }}"),
        "P203",
    );
    rejects(
        &format!("{IMAGE}fn escape(mut x:Image) {{ consume(take x) }}"),
        "P203",
    );
    accepts(&format!(
        "{IMAGE}fn copy(ref x:Image) -> Image {{ x with {{}} }}"
    ));
    rejects(
        &format!(
            "{IMAGE}fn closure() {{ let x=Image(1)\nlet f=fn() -> Nat {{ x.width }}\nconsume(take x)\nf() }}"
        ),
        "P204",
    );
}

#[test]
fn async_calls_keep_the_selected_signature_and_only_schedule_the_outer_call() {
    let result = accepts(
        r#"
import std.files.{Files, read}
fn seven() -> Int { 7 }
fn async(task: Int) -> Int { task }
class Title { construct(text: String) {} }
let callback = seven
let answer: Task[Int] = async callback()
let title = async Title("  Moon  ")
let name: Task[String] = async (await title).text.trim()
log(await name)
log(async (await answer))
export fn read_both() uses Files {
    let first = async read("one")
    let second = async Files.read("two")
    let result = await first
    match result { Ok(text) => log(text), Err(error) => log("missing") }
    match await second { Ok(text) => log(text), Err(error) => log("missing") }
    let again = async read("three")
    match await again { Ok(text) => log(text), Err(error) => log("missing") }
}
"#,
    );
    assert!(
        result
            .types
            .values()
            .any(|ty| ty.to_string() == "Task[Result[String, std.files.FileError]]")
    );
    accepts(&format!(
        "{IMAGE}fn work(n:Nat) {{ log(n) }}\nvar x=Image(1)\nlet a=async work(read(x))\nwrite(mut x)\nawait a"
    ));
    accepts("fn echo(n:Nat)->Nat {n}\nvar x=1\nlet a=async echo(x)\nx=2\nlog(await a)");
    rejects(
        "import std.files.{read}\nexport fn bad() { let job=async read(\"x\")\nmatch await job {Ok(s)=>log(s),Err(e)=>log(e)} }",
        "P301",
    );
    rejects("fn f() {}\nlet t=async f", "P205");
}

#[test]
fn async_group_propagates_only_unobserved_failures_on_each_exit() {
    let source = "class Problem {}\nfn read()->Nat fails Problem { 1 }\n";
    let handled = "match await job { Ok(n)=>log(n), Err(e)=>log(e) }";
    let result = accepts(&format!("{source}
fn implicit() {{ let job=async read() }}
fn nested() {{ scope {{ async read() }} }}
fn propagate() -> Nat {{ try await async read() }}
export fn both(flag:Bool) {{ let job=async read()\nif flag {{ {handled}\nreturn }}\n{handled} }}
export fn all(flag:Bool) {{ let job=async read()\nif flag {{ {handled} }} else {{ {handled} }} }}
export fn choice(flag:Bool) {{ let job=if flag {{ async read() }} else {{ async read() }}\n{handled} }}
export fn from_match(flag:Bool) {{ let job=match flag {{ true=>async read(), false=>async read() }}\n{handled} }}
export fn stored() {{ let job=async read()\nlet r=await job\nlet alias=r\nmatch alias {{ Ok(n)=>log(n), Err(e)=>log(e) }} }}
class Primary {{}}
export fn fail() fails Primary {{ let unused=async read()\nreturn Err(Primary()) }}
fn data() -> Result[Nat,Problem] {{ Err(Problem()) }}
export fn collect() {{ let unused=async data() }}
"));
    for name in ["implicit", "nested", "propagate"] {
        assert_eq!(
            result.functions[&format!("__main__.{name}")].fails,
            [Type::named("__main__.Problem")]
        );
    }
    for body in [
        format!("if flag {{ {handled} }}"),
        format!("if flag {{ return }}\n{handled}"),
        format!("while flag {{ {handled}\nbreak }}"),
        "log(2 < 1 < (match await job { Ok(n)=>n, Err(e)=>0 }))".into(),
        "let unused=await job".into(),
        "await job\nlog(1)".into(),
        "let result=await job\nif flag { match result {Ok(n)=>log(n),Err(e)=>log(e)} }".into(),
    ] {
        rejects(
            &format!("{source}export fn bad(flag:Bool) {{let job=async read()\n{body}}}"),
            "P302",
        );
    }
    rejects(
        &format!("{source}export fn bad() {{ scope {{let _=async read()}} }}"),
        "P302",
    );
    for tail in ["Err(Problem())", "return Err(Problem())"] {
        rejects(
            &format!(
                "{source}export fn data()->Result[Nat,Problem] {{let job=async read()\n{tail}}}"
            ),
            "P302",
        );
    }
    rejects(
        &format!(
            "{source}export fn bad(flag:Bool) {{let a=async read()\nlet b=async read()\nlet job=if flag {{a}} else {{b}}\n{handled}}}"
        ),
        "P302",
    );
}

#[test]
fn async_groups_control_loans_but_do_not_grant_thread_permission() {
    let conflict = checked(&format!(
        "{IMAGE}var x=Image(1)\nlet a=async write(mut x)\nlet b=async write(mut x)"
    ));
    assert!(
        conflict
            .diagnostics
            .iter()
            .any(|d| d.code == "P204" && d.notes.iter().any(|note| note.contains("await a")))
    );
    accepts(&format!(
        "{IMAGE}var x=Image(1)\nlet a=async write(mut x)\nlet alias=a\nrepeat 1 {{ await alias }}\nscope {{ async write(mut x) }}\nread(x)"
    ));
    rejects(
        &format!("{IMAGE}var x=Image(1)\nlet _=async write(mut x)\nscope {{log(1)}}\nread(x)"),
        "P204",
    );
    rejects(
        &format!("{IMAGE}var x=Image(1)\nrepeat 2 {{ async write(mut x) }}"),
        "P204",
    );
    rejects(
        &format!(
            "{LINEAR}var label=Label(\"one\")\nrepeat 2 {{label.name=\"two\"\nasync inspect(label)}}"
        ),
        "P204",
    );
    accepts(&format!(
        "{IMAGE}var x=Image(1)\nrepeat 2 {{ scope {{ async write(mut x)\ncontinue }} }}\nread(x)"
    ));
    rejects(
        &format!("{LINEAR}if true {{let label=Label(\"one\")\nlet job=async inspect(label)}}"),
        "P203",
    );
    accepts(&format!(
        "{LINEAR}fn early() {{if true {{let label=Label(\"one\")\nlet job=async inspect(label)\nreturn}}}}"
    ));
    rejects(
        &format!(
            "{LINEAR}fn bad() {{let label=Label(\"one\")\nlet f=fn() {{inspect(label)}}\nlet job=async f()\nconsume(take label)}}"
        ),
        "P204",
    );
    rejects(
        "var n=0\nfn inc(){n+=1}\nlet a=async inc()\nlet b=async inc()",
        "P204",
    );
    rejects("fn f() {}\nlet a=async f()\nlet b=spawn f()", "P205");
    rejects(
        "import std.concurrency.{thread}\nfn f() {}\nlet a=async f()\nlet b=try thread(f)",
        "P205",
    );
    rejects(
        "fn f() {}\nscope {let run=fn() {let a=async f()\nlet b=spawn f()}}",
        "P205",
    );
    let tail = checked("fn f() {}\nfn leak() {async f()}");
    assert_eq!(tail.diagnostics.len(), 1, "{:?}", tail.diagnostics);
    let error = &tail.diagnostics[0];
    assert_eq!(error.code, "P206");
    assert_eq!(error.span.start.line, 2);
    assert!(error.message.contains("`scope`"));
    rejects(
        "class Box {construct(job:Task[Unit]) {}}\nfn f() {}\nfn leak()->Box {Box(async f())}",
        "P206",
    );
}

#[test]
fn task_conflicts_await_and_disjoint_fields() {
    rejects(
        &format!(
            "{IMAGE}var x=Image(1)\nscope {{ let a=spawn write(mut x)\nlet b=spawn read(x) }}"
        ),
        "P204",
    );
    accepts(&format!(
        "{IMAGE}var x=Image(1)\nscope {{ let a=spawn write(mut x)\nawait a\nread(x) }}"
    ));
    accepts(
        "class C { construct(a:Nat,b:Nat) {} }\nfn change(mut n:Nat) { n=3 }\nlet c=C(1,2)\nscope { let a=spawn change(mut c.a)\nlet b=spawn change(mut c.b) }",
    );
    rejects("fn f() {}\nlet a=spawn f()", "P205");
    rejects(
        "fn f() {}\nfn escape() { scope { return spawn f() } }",
        "P206",
    );
}

#[test]
fn effect_inference_is_transitive_and_exported_contracts_are_checked() {
    let result = accepts(
        "class E {}\neffect Store { fn read() -> Nat fails E }\nfn inner() -> Nat { try Store.read() }\nfn outer() -> Nat { try inner() }\nexport fn api() -> Nat uses Store fails E { try outer() }",
    );
    let outer = &result.functions["__main__.outer"];
    assert!(outer.uses.contains("__main__.Store"));
    assert_eq!(outer.fails, vec![Type::named("__main__.E")]);
    rejects(
        "effect Store { fn read() -> Nat }\nexport fn bad() -> Nat { Store.read() }",
        "P301",
    );
    rejects(
        "class E {}\neffect Store { fn read() -> Nat fails E }\nexport fn bad() -> Nat uses Store { try Store.read() }",
        "P302",
    );
    rejects("fn bad() uses Missing {}", "P300");
}

#[test]
fn provider_operations_follow_canonical_contracts_not_names() {
    accepts(
        "effect E { fn read(n:Int)->Int }\nclass Memory { fn read(n:Int)->Int {n} }\nprovide E=Memory() { log(E.read(7)) }",
    );
    accepts(
        "effect E { fn id[T](take x:T)->T }\nclass Memory { fn id[U](take x:U)->U {x} }\nprovide E=Memory() {log(E.id(take 7))}",
    );
    accepts(
        "class Problem {}\neffect E { fn read()->Int fails Problem }\nclass Memory { fn read()->Int {7} }\nprovide E=Memory() {log(try E.read())}",
    );
    accepts("effect E { fn read()->Int }\nprovide E=Replay(\"fixture.json\") {log(E.read())}");
    for provider in [
        "class FakeProvider {}",
        "class FakeProvider { fn read()->String {\"wrong\"} }",
        "class FakeProvider { fn read(x:Int)->Int {x} }",
        "class FakeProvider { fn read()->Int fails Problem {7} }",
        "class Replay {}",
    ] {
        let name = if provider.starts_with("class Replay") {
            "Replay"
        } else {
            "FakeProvider"
        };
        rejects(
            &format!(
                "class Problem {{}}\neffect E {{ fn read()->Int }}\n{provider}\nprovide E={name}() {{log(E.read())}}"
            ),
            "P300",
        );
    }
    rejects(
        "effect E { fn read(mut x:Int)->Int }\nclass Memory { fn read(x:Int)->Int {x} }\nprovide E=Memory() {}",
        "P300",
    );
    rejects(
        "effect E { fn read(x:Int)->Int }\nclass Memory { fn read(mut x:Int)->Int {x} }\nprovide E=Memory() {}",
        "P300",
    );
    rejects("effect E { fn read()->Int }\nprovide E=1 {}", "P300");
    rejects("effect E { fn read()->Int }\nprovide E=[] {}", "P300");
    rejects(
        "effect E { fn id[T](take x:T)->T }\nclass Memory { fn id[U](take x:U)->String {\"wrong\"} }\nprovide E=Memory() {}",
        "P300",
    );
}

#[test]
fn root_effect_capabilities_are_lexical_and_transitive() {
    let declarations = "effect E { fn read()->Int }\nclass Memory {fn read()->Int {7}}\nfn read()->Int {E.read()}\nfn indirect()->Int {read()}\n";
    rejects(&format!("{declarations}log(E.read())"), "P301");
    rejects(&format!("{declarations}log(indirect())"), "P301");
    rejects(
        &format!("{declarations}provide E=Memory() {{log(read())}}\nlog(read())"),
        "P301",
    );
    accepts(&format!(
        "{declarations}provide E=Memory() {{provide E=Memory() {{log(indirect())}}\nlog(read())}}"
    ));
    let result = accepts(&format!(
        "{declarations}fn handled()->Int {{provide E=Memory() {{return read()}}}}\nlog(handled())"
    ));
    assert!(result.functions["__main__.handled"].uses.is_empty());
    assert!(
        result.functions["__main__.indirect"]
            .uses
            .contains("__main__.E")
    );
    accepts("import std.files.{read}\nlog(try read(\"default-provider\"))");
    rejects(
        "effect E {fn read()->Int}\neffect Other {fn read()->Int}\nclass Memory {fn read()->Int {Other.read()}}\nprovide E=Memory() {log(E.read())}",
        "P301",
    );
    rejects(
        &format!(
            "{declarations}provide E=Memory() {{let callback=fn()->Int {{read()}}\n}}\nlet callback=fn()->Int {{read()}}\nlog(callback())"
        ),
        "P301",
    );
}

#[test]
fn declared_private_effect_and_error_lists_must_be_complete() {
    let effects = "effect A { fn read()->Int }\neffect B { fn read()->Int }\n";
    let body = "{A.read() + B.read()}";
    accepts(&format!("{effects}fn both()->Int {body}"));
    accepts(&format!("{effects}fn both()->Int uses A, B {body}"));
    rejects(&format!("{effects}fn both()->Int uses A {body}"), "P301");
    rejects(
        &format!("{effects}fn both()->Int {body}\nfn caller()->Int uses A {{both()}}"),
        "P301",
    );
    rejects(
        &format!("{effects}fn both()->Int {body}\nexport fn caller()->Int {{both()}}"),
        "P301",
    );
    let errors = "class A {}\nclass B {}\nfn a()->Int fails A {1}\nfn b()->Int fails B {2}\n";
    let body = "{try a() + try b()}";
    accepts(&format!("{errors}fn both()->Int {body}"));
    accepts(&format!("{errors}fn both()->Int fails A, B {body}"));
    rejects(&format!("{errors}fn both()->Int fails A {body}"), "P302");
}

#[test]
fn refined_mutable_places_and_compound_results_preserve_invariants() {
    let score = "type Score=Int{0<=self<=100}\n";
    rejects(
        &format!("{score}fn overwrite(mut n:Int) {{n=200}}\nvar s:Score=90\noverwrite(mut s)"),
        "P101",
    );
    rejects(
        &format!(
            "{score}fn overwrite(mut n:List[Int]) {{n[0]=200}}\nvar s:List[Score]=[90]\noverwrite(mut s)"
        ),
        "P101",
    );
    accepts(&format!(
        "{score}fn overwrite(mut n:Score) {{n=50}}\nvar s:Score=90\noverwrite(mut s)\nfn read(n:Int)->Int {{n}}\nlog(read(s))"
    ));
    accepts(&format!(
        "{score}var s:Score=90\ns+=0\ns*=0\ns=try Score.check(s+50)"
    ));
    rejects(&format!("{score}var s:Score=90\ns+=50"), "P104");
    rejects(&format!("{score}var s:Score=90\ns-=10"), "P104");
    rejects("type Positive=Int{self>0}\nvar n:Positive=1\nn*=0", "P104");
    rejects(
        "type Large=Int{0<=self<=10000}\nvar n:Large=1\nn+=1",
        "P104",
    );
    rejects(
        &format!("{score}fn update(mut s:Score, amount:Int) {{s+=amount}}"),
        "P104",
    );
    let diagnostics = checked(&format!(
        "{score}fn update(mut s:Score) fails std.data.RefinementError {{s+=50}}"
    ))
    .diagnostics;
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "P104")
        .unwrap();
    assert_eq!(
        diagnostic.edit.as_deref(),
        Some("s = try Score.check(s + (50))")
    );
}

#[test]
fn higher_order_thread_inference_and_lifetimes() {
    let imports = "import std.concurrency.{thread,join}\n";
    let result = accepts(&format!(
        "{imports}fn seven()->Int {{7}}\nscope {{let t=try thread(seven)\nlog(try join(t))\nlet u=try thread(fn()->String {{\"hello\"}})\nlog(try join(u))}}"
    ));
    for statement in &result.entry.program.statements {
        if let StmtKind::Scope(block) = &statement.kind
            && let StmtKind::Binding { value, .. } = &block.statements[0].kind
            && let ExprKind::Try(call) = &value.kind
            && let ExprKind::Call { callee, .. } = &call.kind
            && let Type::Function(signature) = &result.types[&callee.id]
        {
            assert_eq!(signature.returns, Type::Task(Box::new(Type::Int)));
            assert!(
                matches!(&signature.parameters[0].ty, Type::Function(callback) if callback.returns == Type::Int)
            );
        }
    }
    rejects(
        &format!("{imports}let t=try thread(fn()->Int {{7}})"),
        "P205",
    );
    rejects(
        &format!("{imports}scope {{let t=try thread(fn(x:Int)->Int {{x}})}}"),
        "P101",
    );
    rejects(
        &format!(
            "{imports}class Problem {{}}\nfn failing()->Int fails Problem {{7}}\nscope {{let t=try thread(failing)}}"
        ),
        "P101",
    );
    let label = "class Label {construct(text:String) {}\ndestruct() {log(text)}}\nfn consume(take label:Label) {}\n";
    accepts(&format!(
        "{imports}{label}fn run() {{scope {{let label=Label(\"one\")\nlet t=try thread(fn()->Nat {{len(label.text)}})\nlog(try join(t))\nconsume(take label)}}}}\nrun()"
    ));
    accepts(&format!(
        "{imports}{label}fn run() {{scope {{let label=Label(\"one\")\nlet callback=fn()->Nat {{len(label.text)}}\nlet t=try thread(callback)\nlog(try join(t))\nconsume(take label)}}}}\nrun()"
    ));
    rejects(
        &format!(
            "{imports}{label}scope {{if true {{let label=Label(\"one\")\nlet t=try thread(fn()->Nat {{len(label.text)}})}}}}"
        ),
        "P203",
    );
    rejects(
        &format!(
            "{imports}{label}scope {{let label=Label(\"one\")\nlet t=try thread(fn()->Nat {{len(label.text)}})\nconsume(take label)\nlog(try join(t))}}"
        ),
        "P204",
    );
    accepts(&format!(
        "{imports}{label}fn make()->Label {{Label(\"one\")}}\nscope {{let t=try thread(make)\nlet label=try join(t)\nconsume(take label)}}"
    ));
    rejects(
        &format!(
            "{imports}{label}fn make()->Label {{Label(\"one\")}}\nscope {{let t=try thread(make)\nlet label=try join(t)\nlet second=try join(t)}}"
        ),
        "P201",
    );
}

#[test]
fn builtin_bounds_reject_unsupported_values_and_linear_clones() {
    accepts(
        "import std.maths.{abs,min,max}\nimport std.data.{sort,contains}\nlog(abs(-7))\nlog(min(\"a\",\"b\"))\nlog(max(1.0,2.0))\nlog(sort([2,1]))\nlog(contains([1,2],1))\nlog(contains(\"ab\",\"a\"))\nlog(len((1,2)))",
    );
    let result = accepts(
        "import std.maths.{abs}\ntype Negative=Int{self<0}\nlet n:Negative=-7\nlet positive=abs(n)",
    );
    let StmtKind::Binding { value, .. } = &result.entry.program.statements[3].kind else {
        panic!()
    };
    assert_eq!(result.types[&value.id], Type::Int);
    for code in [
        "import std.maths.{abs}\nlog(abs(\"bad\"))",
        "import std.maths.{min}\nlog(min(true,false))",
        "import std.maths.{max}\nlog(max([1],[2]))",
        "import std.data.{sort}\nlog(sort([true,false]))",
        "import std.data.{contains}\nlog(contains(1,2))",
        "import std.data.{contains}\nlog(contains([1],\"wrong\"))",
        "log(len(1))",
    ] {
        rejects(code, "P101");
    }
    let label = "class Label {construct(text:String) {}\ndestruct() {log(text)}}\n";
    for operation in [
        "let xs=[Label(\"one\")]\nlog(data.sort(xs))",
        "let xs=[Label(\"one\")]\nlet it=data.iterator(xs)",
        "let items={\"one\":Label(\"one\")}\nlet item=try data.get(items,\"one\")",
        "var items:Map[String,Label]=data.map[String,Label]()\ndata.put(mut items,\"one\",Label(\"one\"))",
        "let items={Label(\"one\"):1}\nlog(data.keys(items))",
        "let items={\"one\":Label(\"one\")}\nlog(data.values(items))",
        "fn next(mut it:data.Iterator[Label]) {let item=try data.next(mut it)}",
    ] {
        rejects(
            &format!("import std.data as data\n{label}{operation}"),
            "P101",
        );
    }
    accepts(
        "import std.data as data\nvar items={\"one\":1}\ndata.put(mut items,\"two\",2)\nlog(try data.get(items,\"one\"))\nlog(data.keys(items))\nlog(data.values(items))\nvar it=data.iterator([1,2])\nlog(try data.next(mut it))\nlog(data.contains(key:1,items:[1,2]))",
    );
}

#[test]
fn first_class_builtin_contracts_survive_aliases_fields_and_branches() {
    accepts(
        "import std.maths.{abs}\nlet f=abs\nlog(f(-7))\nclass Holder[T] {construct(f:T) {}}\nlet holder=Holder(abs)\nlog(holder.f(-7))",
    );
    for code in [
        "import std.maths.{abs}\nlet f=abs\nlog(f(\"bad\"))",
        "import std.maths.{abs}\nclass Holder[T] {construct(f:T) {}}\nlet holder=Holder(abs)\nlog(holder.f(\"bad\"))",
        "import std.maths.{abs}\nlet factory=fn() {abs}\nlet f=factory()\nlog(f(\"bad\"))",
        "let count=len\nlog(count(7))",
        "import std.data.{contains}\nlet search=contains\nlog(search([1],\"wrong\"))",
        "import std.maths.{min,max}\nlet f=if true {min} else {max}\nlog(f(true,false))",
        "import std.concurrency.{thread}\nlet launch_thread=thread\nlet t=try launch_thread(fn()->Int {7})",
    ] {
        rejects(
            code,
            if code.contains("thread") {
                "P205"
            } else {
                "P101"
            },
        );
    }
    accepts(
        "import std.concurrency.{thread,join}\nlet launch_thread=thread\nlet join_thread=join\nscope {let t=try launch_thread(fn()->Int {7})\nlog(try join_thread(t))}",
    );
    rejects(
        "import std.data.{sort}\nclass Label {destruct() {}}\nlet sort_alias=sort\nlog(sort_alias([Label()]))",
        "P101",
    );
    accepts("import std.maths.{min,max}\nlet f=if true {min} else {max}\nlog(f(2,1))");
}

#[test]
fn thread_capture_contracts_survive_callable_storage() {
    let imports = "import std.concurrency.{thread,join}\n";
    let label = "class Label {construct(text:String) {}\ndestruct() {log(text)}}\nfn consume(take label:Label) {}\n";
    accepts(&format!(
        "{imports}{label}fn replace(n:Nat,mut label:Label) {{label.text=\"updated\"}}\nscope {{let owner=Label(\"one\")\nlet t=try thread(fn()->Nat {{len(owner.text)}})\nreplace(try join(t),mut owner)\nconsume(take owner)}}"
    ));
    rejects(
        &format!(
            "{imports}{label}scope {{let owner=Label(\"one\")\nlog(thread(fn()->Nat {{len(owner.text)}}))\nconsume(take owner)}}"
        ),
        "P204",
    );
    let global = "let owner=Label(\"global\")\nfn read_owner()->Nat {len(owner.text)}\nlet callback=read_owner\n";
    accepts(&format!(
        "{imports}{label}{global}scope {{let t=try thread(callback)\nlog(try join(t))\nconsume(take owner)}}"
    ));
    rejects(
        &format!(
            "{imports}{label}{global}scope {{let t=try thread(callback)\nconsume(take owner)\nlog(try join(t))}}"
        ),
        "P204",
    );
    rejects(
        &format!(
            "{imports}{label}{global}scope {{let t=try thread(fn()->Nat {{read_owner()}})\nconsume(take owner)\nlog(try join(t))}}"
        ),
        "P204",
    );
    let stored = "class Holder[T] {construct(take callback:T) {}}\n";
    accepts(&format!(
        "{imports}{label}{stored}fn run() {{scope {{let owner=Label(\"one\")\nlet holder=Holder(take fn()->Nat {{len(owner.text)}})\nlet t=try thread(holder.callback)\nlog(try join(t))\nconsume(take owner)}}}}\nrun()"
    ));
    rejects(
        &format!(
            "{imports}{label}{stored}fn run() {{scope {{let owner=Label(\"one\")\nlet holder=Holder(take fn()->Nat {{len(owner.text)}})\nlet t=try thread(holder.callback)\nconsume(take owner)\nlog(try join(t))}}}}"
        ),
        "P204",
    );
    rejects(
        &format!(
            "{imports}{label}scope {{let owner=Label(\"one\")\nif true {{let callback=fn()->Nat {{len(owner.text)}}\nlet t=try thread(callback)}}}}"
        ),
        "P203",
    );
    rejects(
        &format!(
            "{label}{stored}fn escape() {{let owner=Label(\"one\")\nreturn Holder(take fn()->Nat {{len(owner.text)}})}}"
        ),
        "P203",
    );
    rejects(
        &format!("{imports}fn escape() {{scope {{return thread(fn()->Int {{7}})}}}}"),
        "P206",
    );
    accepts(&format!(
        "{imports}{label}scope {{let owner=Label(\"one\")\nmatch thread(fn()->Label {{log(owner.text)\nLabel(\"new\")}}) {{Ok(t)=>{{let result=try join(t)\nconsume(take owner)\nconsume(take result)}}\nErr(e)=>log(e)}}}}"
    ));
}

#[test]
fn stale_call_contract_policy_cannot_authorize_reuse() {
    let source = "class Label {construct(text:String) {}\ndestruct() {log(text)}}\nfn value()->Nat {7}\nlog(value())";
    let mut previous = accepts(source);
    previous.dependencies.remove("checker:contracts");
    previous.fields.clear();
    previous.linear_types.clear();
    let current = check_reusing(
        unit(source),
        BTreeMap::new(),
        &previous,
        &BTreeSet::from(["body:__main__.value".into()]),
    );
    assert!(current.is_ok(), "{:?}", current.diagnostics);
    assert!(!current.dependencies.contains_key("cache:reused"));
    assert_eq!(current.fields["__main__.Label"]["text"], Type::String);
    assert!(
        current
            .linear_types
            .contains(&Type::named("__main__.Label"))
    );
}

#[test]
fn refinement_proofs_ranges_and_permission_sensitive_edits() {
    accepts(
        "type Score=Int{0 <= self <= 100}\nfn passed(s:Score) -> Bool { s>=80 }\nlog(passed(0))\nlog(passed(100))",
    );
    rejects(
        "type Score=Int{0 <= self <= 100}\nfn passed(s:Score) -> Bool { s>=80 }\npassed(101)",
        "P104",
    );
    let result = checked(
        "import std.data.{RefinementError}\ntype Score=Int{0 <= self <= 100}\nfn use(s:Score) {}\nexport fn api(raw:Int) fails RefinementError { use(raw) }",
    );
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "P104")
        .unwrap();
    assert_eq!(diagnostic.edit.as_deref(), Some("try Score.check(raw)"));
    assert!(diagnostic.review);
    let result = checked(
        "type Score=Int{0 <= self <= 100}\nfn use(s:Score) {}\nfn api(raw:Int) { use(raw) }",
    );
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "P104")
        .unwrap();
    assert!(
        diagnostic
            .edit
            .as_ref()
            .unwrap()
            .starts_with("match Score.check(raw)")
    );
    assert_eq!(
        diagnostic.to_json()["range"],
        serde_json::json!(diagnostic.span.range())
    );
}

#[test]
fn results_match_all_outcomes_and_arm_scope() {
    accepts(
        "fn f() -> Nat { match Ok(1) { Ok(n)=>n\nErr(e)=>0 } }\nlog(f())\nlog(match true { true=>1\nfalse=>0 })",
    );
    rejects("match Ok(1) { Ok(n)=>n }", "P103");
    rejects("match true { true if false=>1\nfalse=>0 }", "P103");
    rejects("match Ok(1) { Ok(n)=>n\nErr(e)=>0 }\nlog(n)", "P100");
    rejects("log(try 1)", "P101");
    rejects("log(await 1)", "P101");
}

#[test]
fn typestate_guarded_error_payload_retains_exact_stage() {
    let result = accepts(
        "state Flow { start New\nNew on Start(n:Nat) -> Active(n)\nActive(n) on Finish if n>0 -> Done(n) }\nlet f=Flow()\nlet a=Start(take f,1)\nmatch Finish(take a) { Ok(done)=>log(\"ok\")\nErr(active)=>{ match Finish(take active) { Ok(done)=>log(\"ok\")\nErr(a)=>log(\"again\") } } }",
    );
    let event = &result.functions["__main__.Flow.Finish"];
    assert!(
        matches!(event.returns, Type::State { ref stage, .. } if stage.as_deref()==Some("Done"))
    );
    assert!(
        matches!(event.fails[0], Type::State { ref stage, .. } if stage.as_deref()==Some("Active"))
    );
    rejects(
        "state Flow { start New\nNew on Start -> Active\nActive on Finish -> Done }\nlet f=Flow()\nFinish(take f)",
        "P401",
    );
}

#[test]
fn concrete_stage_effect_signatures_publish_resolved_payloads() {
    let state = "state Flow {start New\nNew on Start(n:Nat)->Active(n)\nActive(n) on Finish if n==7 -> Done(n)}\n";
    let result = accepts(&format!(
        "{state}effect E {{fn read()->Flow.Active}}\nclass Memory {{fn read()->Flow.Active {{let f=Flow()\nStart(take f,7)}}}}\nprovide E=Memory() {{let value=E.read()\nmatch Finish(take value) {{Ok(done)=>log(\"done\")\nErr(active)=>log(\"refused\")}}}}"
    ));
    assert_eq!(
        result.state_fields["__main__.Flow"]["Active"],
        vec![Type::Nat]
    );
    assert_eq!(result.state_fields["__main__.Flow"]["New"], vec![]);
    assert!(
        matches!(&result.functions["__main__.E.read"].returns, Type::State {stage:Some(stage),..} if stage == "Active")
    );
    rejects(&format!("{state}fn bad(value:Flow.Missing) {{}}"), "P401");
    rejects(
        &format!("{state}fn bad(value:Flow.Active[Nat]) {{}}"),
        "P101",
    );
    rejects(
        &format!(
            "{state}effect E {{fn read()->Flow.Active}}\nclass Memory {{fn read()->Flow.New {{Flow()}}}}\nprovide E=Memory() {{}}"
        ),
        "P300",
    );
}

#[test]
fn module_privacy_named_aliases_and_dependencies() {
    let module = unit(
        "module library\nexport type Number=Nat\nexport fn twice(n:Number) -> Number { n+n }\nfn hidden() {}",
    );
    let modules = BTreeMap::from([("library".into(), module.clone())]);
    let result = check(
        unit(
            "import library as lib\nimport library.{Number,twice}\nfn caller(n:Number) -> Number { lib.twice(n) }\nlog(twice(2))",
        ),
        modules.clone(),
    );
    assert!(result.is_ok(), "{:#?}", result.diagnostics);
    assert!(result.dependencies["body:__main__.caller"].contains("type:library.twice"));
    let rejected = check(unit("import library as lib\nlib.hidden()"), modules);
    assert!(
        rejected
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "P111")
    );
}

#[test]
fn loader_errors_are_user_diagnostics() {
    let entry = unit("import cannot.find");
    assert!(
        load_modules(&entry, &[])
            .unwrap_err()
            .iter()
            .all(|diagnostic| diagnostic.code == "P110")
    );
    let mut entry = unit("");
    entry.program.statements.push(Stmt::new(
        StmtKind::Import(Import {
            module: "../escape".into(),
            runtime_binding: false,
            alias: None,
            names: vec![],
        }),
        Default::default(),
    ));
    assert_eq!(load_modules(&entry, &[]).unwrap_err()[0].code, "P110");
}

#[test]
fn verified_incremental_body_reuse_and_effect_invalidation() {
    let entry = unit("fn answer() -> Nat { 42 }\nfn caller() -> Nat { answer() }\nlog(caller())");
    let previous = check(entry.clone(), BTreeMap::new());
    assert!(previous.is_ok());
    let keys = BTreeSet::from(["body:__main__.caller".into()]);
    let result = check_reusing(entry, BTreeMap::new(), &previous, &keys);
    assert!(result.is_ok());
    assert!(result.dependencies["cache:reused"].contains("type:__main__.caller"));

    let warm = check_reusing(
        result.entry.clone(),
        BTreeMap::new(),
        &result,
        &BTreeSet::from(["body:__main__.answer".into(), "body:__main__.caller".into()]),
    );
    let mut edited = warm.entry.clone();
    if let StmtKind::Function(function) = &mut edited.program.statements[0].kind
        && let Some(body) = &mut function.body
        && let StmtKind::Expression(value) = &mut body.statements[0].kind
    {
        value.kind = ExprKind::Literal(Literal::Int(43));
    } else {
        panic!("expected the answer function's literal body");
    }
    let changed = check_reusing(edited, BTreeMap::new(), &warm, &keys);
    assert!(changed.is_ok());
    assert_eq!(
        changed.dependencies["cache:reused"],
        BTreeSet::from(["body:__main__.caller".into(), "type:__main__.caller".into(),])
    );
}

#[test]
fn declarations_report_invalid_contracts_and_type_arity() {
    for (source, code) in [
        ("fn f() {}\nfn f() {}", "P112"),
        ("fn f(x:Nat,x:Nat) {}", "P112"),
        ("fn f(x:Nat=1,y:Nat) {}", "P101"),
        ("fn f(x) {}", "P101"),
        ("fn f()", "P101"),
        ("let x=1\nlet x=2", "P112"),
        ("class C { var x:Nat=1\nvar x:Nat=2 }", "P112"),
        ("fn f[T](x:T[Nat]) {}", "P101"),
        ("let x:Nat[Int]=1", "P101"),
        ("type A[T]=List[T]\nlet x:A=[]", "P101"),
        ("class C[T] { construct(x:T) {} }\nfn f(x:C) {}", "P101"),
        ("fn f() {}\nlet x:f=1", "P101"),
        ("class C { destruct(x:Nat) {} }", "P101"),
        ("fn f() -> Nat { return }", "P101"),
        ("import missing\nlog(1)", "P110"),
        ("import std.files.{Missing}", "P100"),
        ("import std.files as f\nimport std.files as f", "P112"),
        ("import std.files.{Files}\nimport std.files.{Files}", "P112"),
    ] {
        rejects(source, code);
    }
    accepts("class C { var n:Nat }\nlet c=C(2)\nlog(c.n)\nimport std.maths\nlog(maths.abs(-1))");
}

#[test]
fn expression_forms_and_shape_errors() {
    accepts(
        "let u=()\nlet x=if true { 1 } else { 2 }\nlet y=fn(n:Nat) { n+1 }\nlog(y(x))\nlet pair:Tuple[Nat,String]=(1,\"x\")\nlog(pair[1])\nlog(\"pear\"[0])\nlog(\"pear\".replace(\"p\",\"b\"))\nlog(\"a\" in \"pear\")",
    );
    for source in [
        "log(-true)",
        "log(1==\"x\")",
        "log(true<false)",
        "log((1,2)[3])",
        "log(1[0])",
        "log(Ok())",
        "1(2)",
        "log(1 with {})",
        "class C { construct(n:Nat) {} }\nlog(C(1) with { z:2 })",
        "fn f(a:Nat) {}\nf(a:1,a:2)",
        "fn f[T]() {}\nf()",
    ] {
        rejects(
            source,
            if source.contains("z:2") {
                "P100"
            } else {
                "P101"
            },
        );
    }
    rejects(
        "class C { construct(n:Nat) {} }\nlog(C(1) with { n:2,n:3 })",
        "P112",
    );
    rejects("scope { spawn 1 }", "P205");
    rejects("for x in 1 { log(x) }", "P101");
    accepts(
        "for (key,value) in {\"a\":1} { log(key)\nlog(value) }\nfor char in \"ab\" { log(char) }",
    );
}

#[test]
fn constant_refinement_solver_checks_arithmetic_and_boolean_predicates() {
    for (base, predicate, accepted, rejected) in [
        ("Int", "self > 0 and self < 10", "2 * 3", "0"),
        ("Int", "self >= 0 and self <= 10", "9 - 3", "11"),
        ("Int", "0 < self and 10 > self", "8 / 2", "0"),
        ("Int", "10 >= self and self != 0", "9 % 4", "0"),
        ("Int", "self == 8", "2 ** 3", "7"),
        ("Int", "self == 2 and self <= 5 and self >= 1", "+2", "3"),
        ("Bool", "not self or self", "true", "0"),
        ("Bool", "false implies self", "false", "1"),
        ("Bool", "self and true", "true", "false"),
        ("Bool", "self or false", "true", "false"),
        ("String", "self == \"pear\"", "\"pe\" + \"ar\"", "\"apple\""),
        ("Float", "self >= -2.0 and self < 3.0", "-1.0", "4.0"),
        ("Float", "self <= 4.0 and self > 0.0", "1.0 + 2.0", "5.0"),
        ("Float", "self == 3.0", "4.0 - 1.0", "4.0"),
        ("Float", "self == 6.0", "2.0 * 3.0", "0.0"),
        ("Float", "self == 2.0", "6.0 / 3.0", "0.0"),
    ] {
        accepts(&format!(
            "type R={base}{{{predicate}}}\nfn use(r:R) {{}}\nuse({accepted})"
        ));
        rejects(
            &format!("type R={base}{{{predicate}}}\nfn use(r:R) {{}}\nuse({rejected})"),
            "P104",
        );
    }
    let result = accepts(
        "type Bounded=Int{self>0 and self<10 and self>=3 and self<=7}\nfn f(x:Bounded) -> Int { x }",
    );
    assert_eq!(result.refinements["__main__.Bounded"].lower, Some(3));
    assert_eq!(result.refinements["__main__.Bounded"].upper, Some(7));
    rejects("type R=Int{self==8}\nfn use(r:R) {}\nuse(2**1000)", "P104");
    accepts("let f:Float=2\nlog(2.0+1)\nlog(1.0>=0.0)");
}

#[test]
fn methods_alias_modes_and_scope_end_release() {
    accepts(
        "class C { construct(n:Nat) {}\nfn increment() { if true { repeat 1 { n+=1 } } else { n=0 } }\nfn read() -> Nat { n } }\nlet c=C(1)\nc.increment()\nlog(c.read())",
    );
    rejects(
        "class C { construct(n:Nat) {}\nfn increment() { self.n+=1 } }\nprototype c=C(1)\nc.increment()",
        "P202",
    );
    accepts(&format!(
        "{IMAGE}let x=Image(1)\nscope {{ let alias=x\nread(alias) }}\nwrite(mut x)"
    ));
    for (mode, calls) in [
        ("ref", "read(alias)\nwrite(mut x)"),
        ("mut", "write(mut alias)\nwrite(mut x)"),
        ("take", "consume(take alias)"),
    ] {
        let mut entry = unit(&format!("{IMAGE}let x=Image(1)\nlet alias=x\n{calls}"));
        for statement in &mut entry.program.statements {
            if let StmtKind::Binding {
                pattern:
                    Pattern {
                        kind: PatternKind::Name(name),
                        ..
                    },
                value,
                ..
            } = &mut statement.kind
                && name == "alias"
            {
                *value = Expr::new(
                    ExprKind::Unary {
                        operator: mode.into(),
                        operand: Box::new(value.clone()),
                    },
                    value.span.clone(),
                );
            }
        }
        let result = check(entry, BTreeMap::new());
        assert!(result.is_ok(), "{mode}: {:#?}", result.diagnostics);
    }
    rejects(&format!("{IMAGE}write(mut Image(1))"), "P202");
    rejects(
        &format!("{IMAGE}var x=Image(1)\nvar y=Image(2)\nlet alias=x\ny=alias"),
        "P203",
    );
}

fn rejects_fruits_alias(text: &str) {
    rejects_alias_at(text, "fruits");
}

fn rejects_alias_at(text: &str, target: &str) {
    let result = checked(text);
    let start = text.rfind(target).unwrap();
    assert!(
        result.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "P204"
                && diagnostic.span.file == "test.pr"
                && diagnostic.span.start.offset == start
                && diagnostic.span.end.offset == start + target.len()
        }),
        "expected P204 at the final `{target}` in:\n{text}\n{:#?}",
        result.diagnostics
    );
}

#[test]
fn implicit_calls_borrow_the_globals_they_change() {
    rejects_alias_at(
        r#"var fruits = ["Anjou", "Bosc"]
class Clear { destruct() { fruits = [] } }
let x = fruits[0]
if true {
  let fruits = 1
  scope { let c = Clear() }
}
log(x)"#,
        "{ let c = Clear() }",
    );
    for (declarations, action) in [
        (
            "class Clear { construct() { fruits = [] } }",
            "let make = Clear\nlet c = make()",
        ),
        (
            "fn reset() -> Nat { fruits = []\nreturn 0 }\nclass Clear { var count: Nat = reset() }",
            "let c = Clear()",
        ),
        (
            "class Clear { destruct() { fruits = [] } }\nfn reset() { let c = Clear()\nreturn }",
            "reset()",
        ),
        (
            "class Clear { destruct() { fruits = [] } }
state S { start Empty
Empty on Put(take c: Clear) -> Full(c)
Full(c) on Discard -> Empty }
let full = Put(take S(), take Clear())",
            "let empty = Discard(take full)",
        ),
        (
            "class Clear { destruct() { fruits = [] } }
state S { start Empty
Empty on Put(take c: Clear) -> Full(c) }
var holder = S()",
            "scope { let c = Clear()\nif len(items) == 0 { holder = Put(take holder, take c) } }",
        ),
        (
            "effect Reset { fn clear() }\nclass Provider { fn clear() { fruits = [] } }\nfn reset() { Reset.clear() }",
            "provide Reset = Provider() { reset() }",
        ),
        (
            "effect Reset { fn clear() }
class Wipe { fn clear() { fruits = [] } }
class Guard { destruct() { Reset.clear() } }
fn work() { let g = Guard() }",
            "provide Reset = Wipe() { work() }",
        ),
        (
            "effect Audit { fn record(line: String)
  fn flush() }
class Forward { fn record(line: String) { Audit.flush() }
  fn flush() { fruits = [] } }",
            "provide Audit = Forward() { Audit.record(\"x\") }",
        ),
        (
            "effect Audit { fn note() }
effect Store { fn save() uses Audit
  fn clear() }
class Disk { fn save() uses Audit { Audit.note() }
  fn clear() { fruits = [] } }
class Quiet { fn note() {} }
class Reset { fn note() { Store.clear() } }",
            "provide Audit = Quiet() {
    provide Store = Disk() {
      provide Audit = Reset() { Store.save() }
    }
  }",
        ),
    ] {
        let source = format!(
            "var fruits = [\"Anjou\", \"Bosc\"]\n{declarations}
fn show(mut items: List[String]) {{
  {action}
  log(items[0])
}}
show(mut fruits)"
        );
        rejects_fruits_alias(&source);
        if declarations.contains("uses Audit") {
            rejects_fruits_alias(&source.replace("Audit", "Trace"));
        }
    }
}

#[test]
fn releasing_an_existing_owner_borrows_its_nested_destructor_globals() {
    for release in [
        "pending = []",
        "data.remove(mut pending, 0)",
        "discard(take pending)",
        "provide Dispose = Provider() { Dispose.drop_all(take pending) }",
        "match pending { _ => {} }",
    ] {
        rejects_fruits_alias(&format!(
            r#"
import std.data as data
var fruits = ["Anjou", "Bosc"]
class Clear {{ destruct() {{ fruits = [] }} }}
class Box[T] {{ construct(take value: T) {{}} }}
var pending = [Box(take Box(take Clear()))]
fn discard(take boxes: List[Box[Box[Clear]]]) {{}}
effect Dispose {{ fn drop_all[T](take value: T) }}
class Provider {{ fn drop_all[U](take value: U) {{}} }}
fn show(mut items: List[String]) {{
  {release}
  log(items[0])
}}
show(mut fruits)
"#
        ));
    }
}

#[test]
fn try_releases_an_owner_returned_only_on_success() {
    for action in [
        "let n = try approve()\n  return lease",
        "return keep(take lease, try approve())",
    ] {
        rejects_fruits_alias(&format!(
            r#"var fruits = ["Anjou", "Bosc"]
class Lease {{ destruct() {{ fruits = [] }} }}
class Refused {{}}
fn approve() -> Nat fails Refused {{ return Err(Refused()) }}
fn keep(take lease: Lease, n: Nat) -> Lease {{ return lease }}
fn open(take lease: Lease) -> Lease fails Refused {{
  {action}
}}
fn show(mut items: List[String]) -> Lease fails Refused {{
  match open(take Lease()) {{
    Ok(lease) => {{ return lease }}
    Err(problem) => {{ log(items[0])
      return Err(problem) }}
  }}
}}
match show(mut fruits) {{ Ok(lease) => log("open")
Err(problem) => log("refused") }}"#
        ));
    }
}

#[test]
fn callbacks_use_the_active_provider_and_can_return_an_owner() {
    accepts(
        r#"var lines: List[String] = []
effect Audit { fn record(line: String) }
class Memory { fn record(line: String) { lines = [line] } }
class Silent { fn record(line: String) { log(line) } }
class Lease { destruct() { lines = [] } }
fn each(names: List[String], f: fn(String) -> Unit uses Audit) {
  for n in names { f(n) }
}
fn greet(mut names: List[String], take lease: Lease) -> Lease {
  each(names, fn(n: String) { Audit.record(n) })
  return lease
}
provide Audit = Memory() { Audit.record("m") }
provide Audit = Silent() {
  let owner = greet(mut lines, take Lease())
  each(lines, fn(n: String) { Audit.record(n) })
}"#,
    );
}

#[test]
fn global_and_closure_captures_participate_in_task_race_checks() {
    rejects(
        "var n:Nat=0\nfn increment() { n+=1 }\nscope { let a=spawn increment()\nlet b=spawn increment() }",
        "P204",
    );
    rejects(
        "var n:Nat=0\nfn read() -> Nat { n }\nfn increment() { n+=1 }\nscope { let a=spawn increment()\nlet b=spawn read() }",
        "P204",
    );
    accepts(
        "var n:Nat=0\nfn increment() { n+=1 }\nscope { let a=spawn increment()\nawait a\nlet b=spawn increment() }",
    );
    rejects(
        &format!(
            "{IMAGE}let x=Image(1)\nlet alias=x\nfn later() -> Nat {{ read(alias) }}\nwrite(mut x)\nlog(later())"
        ),
        "P204",
    );
    rejects(
        &format!(
            "{IMAGE}let x=Image(1)\nlet f=fn() -> Nat {{ x.width }}\nscope {{ let task=spawn write(mut x)\nf() }}"
        ),
        "P204",
    );
    rejects(
        &format!("{IMAGE}let x=Image(1)\nlet f=fn() {{ consume(take x) }}"),
        "P203",
    );
    rejects("var x=0\nlet f=fn() { x=1 }", "P202");
}

#[test]
fn projected_aliases_partial_moves_and_unknown_indices() {
    accepts(
        "class C { construct(a:Nat,b:Nat) {} }\nfn write(mut n:Nat) { n=2 }\nlet c=C(1,2)\nscope { let a=spawn write(mut c.a)\nlog(c.b) }",
    );
    rejects(
        "fn write(mut n:Nat) { n=2 }\nvar xs=[1,2]\nlet i=0\nscope { let a=spawn write(mut xs[i])\nlet b=spawn write(mut xs[1]) }",
        "P204",
    );
    accepts(
        "fn write(mut n:Nat) { n=2 }\nvar xs=[1,2]\nscope { let a=spawn write(mut xs[0])\nlet b=spawn write(mut xs[1]) }",
    );
    rejects(
        &format!(
            "{IMAGE}class Pair {{ construct(a:Image,b:Image) {{}} }}\nlet p=Pair(Image(1),Image(2))\nconsume(take p.a)\nlog(p)"
        ),
        "P201",
    );
    accepts(&format!(
        "{IMAGE}class Pair {{ construct(a:Image,b:Image) {{}} }}\nlet p=Pair(Image(1),Image(2))\nconsume(take p.a)\nread(p.b)\np.a=Image(3)\nlog(p)"
    ));
    rejects(
        &format!("{IMAGE}let pair=(Image(1),Image(2))\nlet(a,b)=pair\nconsume(take a)"),
        "P203",
    );
}

#[test]
fn typed_results_annotations_multi_error_inference_and_patterns() {
    accepts(
        "fn f() -> Result[Nat,String] { if true { return Ok(1) }\nErr(\"bad\") }\nlet value:Result[Nat,String]=f()\nmatch value { Ok(n)=>log(n)\nErr(e)=>log(e) }",
    );
    accepts(
        "class A {}\nclass B {}\nfn a() -> Nat fails A { Err(A()) }\nfn b() -> Nat fails B { Err(B()) }\nfn both(flag:Bool) -> Nat { if flag { return try a() }\ntry b() }\nexport fn api() -> Nat fails A,B { try both(false) }",
    );
    accepts("match 2 { 1=>log(1)\n_=>log(2) }\nmatch false { any=>log(any) }");
    rejects("let(a,b)=1", "P101");
    rejects("let(a,b,c)=(1,2)", "P101");
    rejects("match Ok(1) { Ok(a,b)=>log(a)\nErr(e)=>log(e) }", "P101");
    rejects("match 1 { Ok(a)=>a\n_=>0 }", "P101");
    rejects("var a=true\na+=true", "P101");
    rejects("var(a,b)=(1,2)\n(a,b)=3", "P101");
    let mut invalid_assignment = unit("var x=1\nx=2");
    if let StmtKind::Assignment { target, .. } = &mut invalid_assignment.program.statements[1].kind
    {
        target.kind = ExprKind::Literal(Literal::Nat(1));
    }
    assert!(
        check(invalid_assignment, BTreeMap::new())
            .diagnostics
            .iter()
            .any(|error| error.code == "P200")
    );
}

#[test]
fn state_declaration_validation_and_forward_stage_inference() {
    accepts(
        "state S { start A\nB(n) on End if n>0 -> C(n)\nA on Begin(n:Nat) -> B(n) }\nlet s=S()\nlet b=Begin(take s,1)\nmatch End(take b) { Ok(c)=>log(1)\nErr(b)=>log(0) }",
    );
    for source in [
        "state S { start A\nMissing on Go -> B }",
        "state S { start A\nA(n) on Go -> B }",
        "state S { start A(1)\nA on Go -> B }",
        "state S { start A\nA on One(n:Nat) -> B(n)\nA on Two(s:String) -> B(s) }",
        "effect E { fn read() -> Bool }\nfn allowed() -> Bool uses E { E.read() }\nstate S { start A\nA on Go if allowed() -> B }",
    ] {
        rejects(source, "P401");
    }
    rejects("model M for Missing { always true }", "P400");
    rejects("class C {}\nmodel M for C { always true }", "P400");
    rejects(
        "state A { start New\nNew on Go -> End }\nstate B { start New\nNew on Go -> End }",
        "P112",
    );
}

#[test]
fn effect_providers_and_reused_signatures_invalidate_safely() {
    rejects("effect E { fn f() }\nprovide E=1 { log(1) }", "P300");
    let before = unit(
        "class E {}\neffect Store { fn read() -> Nat fails E }\nfn inner() -> Nat { 1 }\nfn caller() -> Nat { inner() }",
    );
    let previous = check(before, BTreeMap::new());
    assert!(previous.is_ok());
    let after = unit(
        "class E {}\neffect Store { fn read() -> Nat fails E }\nfn inner() -> Nat { try Store.read() }\nfn caller() -> Nat { inner() }",
    );
    let result = check_reusing(
        after,
        BTreeMap::new(),
        &previous,
        &BTreeSet::from(["body:__main__.caller".into()]),
    );
    assert!(
        result.functions["__main__.caller"]
            .uses
            .contains("__main__.Store")
    );
    assert!(!result.dependencies.contains_key("cache:reused"));
    let duplicated = check(
        unit("module example\nlog(1)"),
        BTreeMap::from([("example".into(), unit("module example\nlog(2)"))]),
    );
    assert!(
        duplicated
            .diagnostics
            .iter()
            .any(|error| error.code == "P110")
    );
}

#[test]
fn structural_generic_inference_and_callable_branch_contracts() {
    accepts("fn first[T](take pair:Tuple[T,T]) -> T { pair[0] }\nlog(first(take (1,2)))");
    accepts("fn read[T](values:List[T]) -> Nat { len(values) }\nlog(read([1,2]))");
    accepts(
        "fn pass[T](take value:Result[T,String]) -> Result[T,String] { value }\nlog(pass(take Ok(2)))",
    );
    accepts("fn id[T](take value:T) -> T { value }\nlog(id[Nat](take 1))");
    rejects(
        "fn id[T](take value:T) -> T { value }\nid[Nat,String](take 1)",
        "P101",
    );
    accepts(
        "effect E { fn read() -> Nat }\nlet f=if true { fn() -> Nat { E.read() } } else { fn() -> Nat { 1 } }\nprovide E=Replay(\"fixture.json\") {log(f())}",
    );
    accepts(
        "class E {}\nfn failing() -> Nat fails E { Err(E()) }\nlet f=if true { fn() -> Nat { try failing() } } else { fn() -> Nat { 1 } }\nmatch f() { Ok(n)=>log(n)\nErr(e)=>log(e) }",
    );
    accepts(
        "fn work() -> Nat { 1 }\nfn inspect[T](task:Task[T]) -> Nat { 1 }\nscope { let task=spawn work()\nlog(inspect(task)) }",
    );
    accepts(
        "let value=if true { Ok(1) } else { Err(\"bad\") }\nmatch value { Ok(n)=>log(n)\nErr(e)=>log(e) }",
    );
    accepts(
        "state S { start A\nA on Go -> B }\nfn name(s:S) -> String { \"state\" }\nlet s=if true { S() } else { Go(take S()) }\nlog(name(s))",
    );
}

#[test]
fn imported_values_and_cross_module_task_captures() {
    let modules = BTreeMap::from([(
        "library".into(),
        unit(
            "module library\nclass C { construct(n:Nat) {} }\nexport prototype example=C(1)\nvar count:Nat=0\nexport fn increment() { count+=1 }\nexport fn read() -> Nat { count }",
        ),
    )]);
    let accepted = check(
        unit("import library as lib\nimport library.{example}\nlog(example.n)\nlog(lib.example.n)"),
        modules.clone(),
    );
    assert!(accepted.is_ok(), "{:#?}", accepted.diagnostics);
    let rejected = check(
        unit(
            "import library as lib\nscope { let a=spawn lib.increment()\nlet b=spawn lib.read() }",
        ),
        modules,
    );
    assert!(
        rejected
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "P204"),
        "{:#?}",
        rejected.diagnostics
    );
    for source in [
        "import std.files.{Files}\nlog(Files)",
        "type Number=Nat\nlog(Number)",
        "import std.maths as maths\nlog(maths)",
        "import std.files as files\nlog(files.Files)",
        "import std.data as data\nlog(data.Iterator)",
    ] {
        rejects(source, "P101");
    }
    accepts("log(\"a\".bytes()[0])");
}

#[test]
fn module_loader_handles_cycles_declaration_mismatches_and_bad_sources() {
    let relative = PathBuf::from(format!("tests/loader-fixture-{}", std::process::id()));
    fs::create_dir_all(relative.join("cycle")).unwrap();
    fs::write(
        relative.join("cycle/a.pr"),
        "module cycle.a\nimport cycle.b\nexport fn a() {}",
    )
    .unwrap();
    fs::write(
        relative.join("cycle/b.pr"),
        "module cycle.b\nimport cycle.a\nexport fn b() {}",
    )
    .unwrap();
    fs::write(relative.join("wrong.pr"), "module not_wrong\nlog(1)").unwrap();
    fs::write(relative.join("syntax.pr"), "fn {").unwrap();
    fs::write(relative.join("encoding.pr"), [0xff, 0xfe]).unwrap();
    let modules = load_modules(&unit("import cycle.a"), std::slice::from_ref(&relative)).unwrap();
    assert_eq!(
        modules
            .keys()
            .filter(|name| name.starts_with("cycle."))
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["cycle.a", "cycle.b"]
    );
    assert!(
        load_modules(&unit("import wrong"), std::slice::from_ref(&relative))
            .unwrap_err()
            .iter()
            .any(|error| error.message.contains("must declare"))
    );
    assert!(
        load_modules(&unit("import syntax"), std::slice::from_ref(&relative))
            .unwrap_err()
            .iter()
            .any(|error| error.code.starts_with("P0"))
    );
    assert!(
        load_modules(&unit("import encoding"), std::slice::from_ref(&relative))
            .unwrap_err()
            .iter()
            .any(|error| error.message.contains("Cannot read"))
    );
    fs::remove_dir_all(relative).unwrap();
}

#[test]
fn explicit_ast_invalid_contracts_never_succeed_silently() {
    let mut input = unit("effect E { fn read() -> Nat }");
    if let StmtKind::Effect(effect) = &mut input.program.statements[0].kind {
        effect.operations[0].body = Some(Block::default());
    }
    assert!(
        check(input, BTreeMap::new())
            .diagnostics
            .iter()
            .any(|error| error.code == "P300")
    );
    let mut input = unit("log(1.0)");
    if let StmtKind::Expression(Expr {
        kind: ExprKind::Call { arguments, .. },
        ..
    }) = &mut input.program.statements[0].kind
    {
        arguments[0].value.kind = ExprKind::Literal(Literal::Float(f64::INFINITY));
    }
    assert!(
        check(input, BTreeMap::new())
            .diagnostics
            .iter()
            .any(|error| error.code == "P101")
    );
    let mut input = unit("log(1<2)");
    if let StmtKind::Expression(Expr {
        kind: ExprKind::Call { arguments, .. },
        ..
    }) = &mut input.program.statements[0].kind
    {
        arguments[0].value.kind = ExprKind::CompareChain {
            operands: vec![],
            operators: vec![],
        };
    }
    assert!(
        check(input, BTreeMap::new())
            .diagnostics
            .iter()
            .any(|error| error.code == "P101")
    );
    let mut input = unit("state S { start A\nA on Go -> B }\nmodel M for S { always true }");
    if let StmtKind::Model(model) = &mut input.program.statements[1].kind {
        model.properties[0].kind = "unknown".into();
    }
    assert!(
        check(input, BTreeMap::new())
            .diagnostics
            .iter()
            .any(|error| error.code == "P400")
    );
}

#[test]
fn capture_contract_changes_invalidate_cached_caller_ownership_work() {
    let previous = checked(
        "var n:Nat=0\nfn changed() {}\nfn caller() { changed() }\nscope { let a=spawn caller()\nlet b=spawn caller() }",
    );
    assert!(previous.is_ok());
    let after = unit(
        "var n:Nat=0\nfn changed() { n+=1 }\nfn caller() { changed() }\nscope { let a=spawn caller()\nlet b=spawn caller() }",
    );
    let result = check_reusing(
        after,
        BTreeMap::new(),
        &previous,
        &BTreeSet::from(["body:__main__.caller".into()]),
    );
    assert!(
        result.diagnostics.iter().any(|error| error.code == "P204"),
        "{:#?}",
        result.diagnostics
    );
    assert!(!result.dependencies.contains_key("cache:reused"));
    let previous = checked("var n:Nat=0\nfn read() -> Nat { n }\nlog(read())");
    let result = check_reusing(
        previous.entry.clone(),
        BTreeMap::new(),
        &previous,
        &BTreeSet::from(["body:__main__.read".into()]),
    );
    assert!(result.is_ok());
    assert!(result.dependencies["cache:reused"].contains("body:__main__.read"));
}

const LINEAR: &str = "class Label { construct(name:String) {}\ndestruct() { log(name) } }\nclass Problem {}\nfn make() -> Label fails Problem { Label(\"Anjou\") }\nfn inspect(label:Label) { log(label.name) }\nfn consume(take label:Label) {}\n";

#[test]
fn linear_results_are_moved_once_and_explicit_copies_are_distinct() {
    accepts(&format!(
        "{LINEAR}let label=try make()\nlog(\"before\")\nconsume(take label)\nlog(\"after\")"
    ));
    rejects(
        &format!("{LINEAR}let result=make()\nlet label=try result\nlet again=try result"),
        "P201",
    );
    rejects(
        &format!(
            "{LINEAR}let result=make()\nmatch result {{ Ok(label)=>consume(take label)\nErr(error)=>log(error) }}\nlog(result)"
        ),
        "P201",
    );
    accepts(&format!(
        "{LINEAR}let label=Label(\"first\")\nlet second=label with {{name:\"second\"}}\nconsume(take label)\nconsume(take second)"
    ));
    rejects(
        &format!("{LINEAR}let label=Label(\"x\")\nlet values=[label]"),
        "P203",
    );
    rejects(
        &format!("{LINEAR}let label=Label(\"x\")\nlet result=Ok(label)"),
        "P203",
    );
    accepts(&format!(
        "{LINEAR}let label=Label(\"x\")\nlet result=Ok(take label)"
    ));
    rejects(
        &format!("{LINEAR}class Shelf {{ construct(label:Label) {{}} }}"),
        "P203",
    );
    accepts(&format!(
        "{LINEAR}class Shelf {{ construct(take label:Label) {{}} }}\nlet label=Label(\"x\")\nlet shelf=Shelf(take label)\nlog(shelf.label.name)"
    ));
}

#[test]
fn task_result_moves_and_borrow_owner_lifetimes_are_enforced() {
    rejects(
        &format!(
            "{LINEAR}scope {{ let task=spawn make()\nlet result=await task\nlet repeated=await task }}"
        ),
        "P201",
    );
    accepts(
        "fn text() -> String { \"pear\" }\nscope { let task=spawn text()\nlog(await task)\nlog(await task) }",
    );
    rejects(
        &format!(
            "{LINEAR}scope {{ if true {{ let label=Label(\"x\")\nlet task=spawn inspect(label) }} }}"
        ),
        "P203",
    );
    accepts(&format!(
        "{LINEAR}scope {{ let label=Label(\"x\")\nlet task=spawn inspect(label) }}"
    ));
    accepts(&format!(
        "{LINEAR}scope {{ if true {{ let label=Label(\"x\")\nlet task=spawn inspect(label)\nawait task }} }}"
    ));
    rejects(
        "fn write(mut n:Nat) { n=2 }\nscope { if true { var n=1\nlet task=spawn write(mut n) } }",
        "P203",
    );
    accepts(
        "fn read(s:String) { log(s) }\nscope { if true { let s=\"pear\"\nlet task=spawn read(s) } }",
    );
}

#[test]
fn linear_metadata_tracks_nested_classes_states_and_generic_instances() {
    let result = accepts(&format!(
        "{LINEAR}class Box[T] {{ construct(take value:T) {{}} }}\nlet plain=Box(take 1)\nlet owner=Box(take Label(\"x\"))\nstate S {{ start Empty\nEmpty on Set(take label:Label) -> Full(label) }}\nlet empty=S()\nlet full=Set(take empty,take Label(\"state\"))"
    ));
    assert!(pear_checker::is_linear(
        &result,
        &Type::named("__main__.Label")
    ));
    assert!(!pear_checker::is_linear(&result, &Type::String));
    assert!(pear_checker::is_linear(
        &result,
        &Type::Named("__main__.Box".into(), vec![Type::named("__main__.Label")])
    ));
    assert!(!pear_checker::is_linear(
        &result,
        &Type::Named("__main__.Box".into(), vec![Type::Nat])
    ));
    assert!(pear_checker::is_linear(
        &result,
        &Type::State {
            machine: "__main__.S".into(),
            stage: Some("Full".into())
        }
    ));
    assert!(!pear_checker::is_linear(
        &result,
        &Type::State {
            machine: "__main__.S".into(),
            stage: Some("Empty".into())
        }
    ));
    let result = checked(
        "import std.net.{Socket}\nclass Holder { construct(take socket:Socket) {} }\nfn duplicate(ref value:Holder) -> Holder { value with {} }",
    );
    assert!(result.diagnostics.iter().any(|error| error.code == "P203"));
    assert!(pear_checker::is_linear(
        &result,
        &Type::named("__main__.Holder")
    ));
    rejects(
        "import std.desktop.{Window}\nfn duplicate(window:Window)->Window { window }",
        "P203",
    );
}

#[test]
fn canonical_statement_symbols_disambiguate_providers_and_prototypes() {
    let result = accepts(
        "effect Files { fn read() -> String }\nprovide Files=Replay(\"fixture\") { log(Files.read()) }\nprototype String { fn size() -> Nat { len(self) } }",
    );
    assert_eq!(
        result.symbols[&result.entry.program.statements[1].id],
        "__main__.Files"
    );
    assert_eq!(
        result.symbols[&result.entry.program.statements[2].id],
        "String"
    );
    let result =
        accepts("class Union {}\nclass Other {}\nfn f() -> Nat fails Union,Other { Err(Union()) }");
    assert_eq!(
        result.functions["__main__.f"].fails,
        vec![Type::named("__main__.Other"), Type::named("__main__.Union")]
    );
}

#[test]
fn closures_preserve_capture_aliases_and_infer_explicit_returns() {
    accepts("let f=fn(n:Nat) { if n>0 { return n }\nreturn 0 }\nlog(f(1))");
    accepts("let f=fn() { return Ok(1) }\nmatch f() { Ok(n)=>log(n)\nErr(e)=>log(e) }");
    rejects(
        "let f=fn(n:Nat) { if n>0 { return n }\nreturn \"bad\" }",
        "P101",
    );
    rejects(
        &format!(
            "{LINEAR}let owner=Label(\"x\")\nlet f=fn() {{ inspect(owner) }}\nlet alias=f\nconsume(take owner)\nalias()"
        ),
        "P204",
    );
    rejects(
        &format!(
            "{LINEAR}let factory=fn() {{ let owner=Label(\"x\")\nfn() {{ inspect(owner) }} }}"
        ),
        "P203",
    );
    rejects(
        "let global=fn() {}\nscope { let local=fn() {}\nglobal=local }",
        "P200",
    );
}

#[test]
fn exported_constructors_and_methods_obey_effect_contracts() {
    rejects(
        "effect E { fn read() -> Nat }\nexport class C { construct() { E.read() } }",
        "P301",
    );
    rejects(
        "effect E { fn read() -> Nat }\nexport class C { fn read() -> Nat { E.read() } }",
        "P301",
    );
    let result = accepts(
        "effect E { fn read() -> Nat }\nclass C { construct() { E.read() } }\nfn make() -> C { C() }",
    );
    assert!(result.functions["__main__.C"].uses.contains("__main__.E"));
}

#[test]
fn ambiguous_events_and_unsupported_local_declarations_are_diagnosed() {
    rejects("state S { start A\nA on Go -> B\nA on Go -> C }", "P401");
    rejects(
        "state S { start A\nA on Go(n:Nat) -> B\nB on Go(s:String) -> C }",
        "P401",
    );
    rejects("fn outer() { fn inner() {} }", "P102");
    rejects("scope { class Local {} }", "P102");
}

#[test]
fn loop_exit_edges_keep_moves_and_reinitializations_separate() {
    accepts(&format!(
        "{IMAGE}let image=Image(1)\nrepeat 10 {{ consume(take image)\nbreak }}"
    ));
    rejects(
        &format!(
            "{IMAGE}let image=Image(1)\nrepeat 10 {{ if true {{ consume(take image)\nbreak }} }}\nread(image)"
        ),
        "P201",
    );
    rejects(
        &format!("{IMAGE}let image=Image(1)\nrepeat 10 {{ consume(take image)\ncontinue }}"),
        "P201",
    );
    accepts(&format!(
        "{IMAGE}var image=Image(1)\nrepeat 10 {{ consume(take image)\nimage=Image(2)\ncontinue }}\nread(image)"
    ));
    accepts(&format!(
        "{IMAGE}let image=Image(1)\nrepeat 0 {{ consume(take image) }}\nread(image)"
    ));
    rejects("repeat 1 { let f=fn() { break } }", "P102");
    rejects("let f=fn(n:Nat) { if n>0 { return n } }", "P101");
    rejects("let f=fn() -> Nat { let x=1 }", "P101");
}

#[test]
fn typestate_assignments_merge_paths_and_check_loop_back_edges() {
    let state = "state S { start A\nA on Go -> B\nB on Finish -> C }\n";
    accepts(&format!(
        "{state}var current=S()\ncurrent=Go(take current)\nlet done=Finish(take current)"
    ));
    accepts(&format!(
        "{state}var current=S()\nif true {{ current=Go(take current) }} else {{ current=Go(take current) }}\nlet done=Finish(take current)"
    ));
    rejects(
        &format!(
            "{state}var current=S()\nif true {{ current=Go(take current) }}\nlet done=Finish(take current)"
        ),
        "P401",
    );
    rejects(
        &format!("{state}var current=S()\nrepeat 2 {{ current=Go(take current) }}"),
        "P401",
    );
    accepts(&format!(
        "{state}var current=S()\nrepeat 2 {{ current=Go(take current)\nbreak }}"
    ));
}

#[test]
fn state_payloads_do_not_duplicate_linear_owners_or_hide_effects() {
    rejects(
        &format!("{LINEAR}state S {{ start Empty\nEmpty on Set(label:Label) -> Full(label) }}"),
        "P203",
    );
    rejects(
        &format!(
            "{LINEAR}state S {{ start Empty\nEmpty on Set(take label:Label) -> Full(label,label) }}"
        ),
        "P201",
    );
    rejects(
        "effect E { fn read() -> Nat }\nstate S { start Empty\nEmpty on Set -> Full(E.read()) }",
        "P401",
    );
}

#[test]
fn secrets_must_be_used_explicitly_before_they_become_text() {
    let header =
        "import std.secret as secret\nimport std.json as json\nlet token = secret.create(\"x\")\n";
    accepts(&format!(
        "{header}let text = \"a\" + token.use()\nlet copy = token\nlog(token)"
    ));
    for text in [
        "let text: String = token",
        "let text = json.from_string(token)",
        "let text = json.stringify(token)",
        "let bytes = token.bytes()",
    ] {
        assert!(
            !check(unit(&format!("{header}{text}")), BTreeMap::new()).is_ok(),
            "{text}"
        );
    }
}

#[test]
fn text_joined_with_a_secret_warns_that_it_stays_redacted() {
    for text in [
        "let text: String = \"a\" + token",
        "let text: String = token + \"a\"",
        "var text = \"a\"\ntext += token",
    ] {
        let result = accepts(&format!(
            "import std.secret as secret\nlet token = secret.create(\"x\")\n{text}"
        ));
        let [warning] = result.diagnostics.as_slice() else {
            panic!("{text}: {:#?}", result.diagnostics)
        };
        assert_eq!(
            (warning.code.as_str(), warning.severity),
            ("P602", Severity::Warning)
        );
    }
    rejects(
        "import std.secret as secret\nlet token = secret.create(\"x\")\nlet text = token + token",
        "P101",
    );
}
