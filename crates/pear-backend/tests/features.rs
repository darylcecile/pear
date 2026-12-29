use pear_core::{
    SourceFile,
    contracts::{BuildOptions, CheckResult, ModuleUnit, Target},
};
use std::{collections::BTreeMap, fs, path::PathBuf, process::Command};

fn unit(path: &str, text: &str) -> ModuleUnit {
    let source = SourceFile::new(path, text);
    let program = pear_parser::parse(&source).unwrap_or_else(|errors| panic!("{errors:#?}"));
    ModuleUnit { source, program }
}

fn execute(entry: ModuleUnit, modules: BTreeMap<String, ModuleUnit>, expected: &str) -> String {
    let program = pear_checker::check(entry, modules);
    assert!(program.is_ok(), "{:#?}", program.diagnostics);
    let result = CheckResult {
        program,
        proofs: vec![],
        diagnostics: vec![],
        reused: vec![],
        repeated: vec![],
    };
    let name = std::thread::current()
        .name()
        .unwrap_or("features")
        .to_owned();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/backend-features")
        .join(format!("{}-{name}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let options = BuildOptions {
        target: Target::Jit,
        optimize: 2,
        debug: true,
        cache_dir: root.join("cache"),
        output: Some(root.join("program")),
        ..Default::default()
    };
    let jit = pear_backend::run(&result, &[], &options).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, expected);
    let artifact = pear_backend::compile(
        &result,
        &BuildOptions {
            target: Target::Native,
            ..options
        },
    )
    .unwrap();
    let generated = fs::read_to_string(artifact.llvm_ir).unwrap();
    let output = Command::new(artifact.path).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
    fs::remove_dir_all(root).unwrap();
    generated
}

#[test]
fn binary_comparisons_handle_literals_on_either_side_and_boxed_values() {
    use pear_core::ast::{ExprKind, StmtKind};

    let mut entry = unit(
        "comparisons.pr",
        r#"
let word = "po" + "iré"
let other = "plum"
log(word == "poiré")
log("poiré" != word)
log(word == other)
log(other < word)
log(word in [other, word])
"#,
    );
    // The parser emits chains, but generated expressions also use binary comparisons.
    for statement in &mut entry.program.statements {
        let StmtKind::Expression(call) = &mut statement.kind else {
            continue;
        };
        let ExprKind::Call { arguments, .. } = &mut call.kind else {
            unreachable!()
        };
        let comparison = &mut arguments[0].value;
        let ExprKind::CompareChain {
            operands,
            operators,
        } = &comparison.kind
        else {
            unreachable!()
        };
        comparison.kind = ExprKind::Binary {
            left: Box::new(operands[0].clone()),
            operator: operators[0].clone(),
            right: Box::new(operands[1].clone()),
        };
    }
    execute(entry, BTreeMap::new(), "true\nfalse\nfalse\ntrue\ntrue\n");
}

#[test]
fn scalar_tuples_snapshot_values_before_binding_or_assigning_names() {
    let generated = execute(
        unit(
            "swap.pr",
            r#"
var count = 3
fn show(n: Nat) -> Nat { log(n); n }
fn swap(mut other: Nat) {
  var (a, b) = (show(1), show(2))
  (a, b) = (b, a)
  if true {
    let (a, b) = (b, a)
    log(a)
    log(b)
  }
  (other, count, a) = (show(a), show(other), count)
  log(a)
}
fn run() {
  var (first, second) = (4, 5)
  swap(mut first)
  (first, second) = (second, first)
  log(first)
  log(second)
}
run()
log(count)
"#,
        ),
        BTreeMap::new(),
        "1\n2\n1\n2\n2\n4\n3\n5\n2\n4\n",
    );
    assert!(
        !generated.contains("call ptr @pear_sequence_owned("),
        "{generated}"
    );
}

#[test]
fn loops_preserve_borrowed_pairs_and_evaluate_named_bounds_in_source_order() {
    execute(
        unit(
            "pairs.pr",
            r#"
import std.data
fn bound(i: Int) -> Int { log(i); i }
let pairs = [(1, "one"), (2, "two")]
fn show() {
  var (n, text) = (0, "")
  for pair in pairs {
    (n, text) = pair
    log(text)
    log(pair)
  }
  for (_, name) in pairs { prototype label = name; log(label) }
  for _ in data.range(end: bound(3), begin: bound(1)) { log(n) }
}
show()
"#,
        ),
        BTreeMap::new(),
        "one\n(1, one)\ntwo\n(2, two)\none\ntwo\n3\n1\n2\n2\n",
    );
}

#[test]
fn taking_a_map_entry_from_a_branch_preserves_the_global_source() {
    execute(
        unit(
            "map-entry.pr",
            r#"
let stock = {"pear": 3, "plum": 5}
let count = stock["pear"]
var selected = if count > 0 { stock } else { {"pear": 0} }
let result = Ok(take selected["pear"])
match result { Ok(n) => log(n); Err(_) => log("missing") }
log(selected["plum"])
log(stock["pear"])
"#,
        ),
        BTreeMap::new(),
        "3\n5\n3\n",
    );
}

#[test]
fn immediately_matched_scalar_results_do_not_allocate_wrappers() {
    let generated = execute(
        unit(
            "compact-result.pr",
            r#"
fn payload(n: Int) -> Int { log("payload"); n + 1 }
fn choose(n: Int) -> Int {
  match Ok(payload(n)) {
    Ok(x) if x > 10 => x
    Ok(x) => x * 2
    Err(_) => n
  }
}
fn failure() -> Nat {
  match Err(7) {
    Ok(_) => 0
    Err(n) => n
  }
}
fn branch(flag: Bool, n: Int, m: Int) -> Int {
  let result = if flag { Ok(n) } else { Err(-m) }
  match result {
    Ok(value) if value > 0 => value
    Err(value) => value
    _ => n
  }
}
log(choose(2))
log(choose(11))
log(failure())
log(branch(true, 19, 23))
log(branch(false, 19, 23))
log(branch(true, -1, 23))
"#,
        ),
        BTreeMap::new(),
        "payload\n6\npayload\n12\n7\n19\n-23\n-1\n",
    );
    assert!(!generated.contains("call ptr @pear_result("), "{generated}");
}

#[test]
fn named_and_linear_results_keep_the_boxed_path() {
    let generated = execute(
        unit(
            "boxed-result.pr",
            r#"
class Label {
  construct(name: String) {}
  destruct() { log(name) }
}
fn consume(take item: Label) {}
fn boxed(flag: Bool, n: Int, m: Int) -> Int {
  let result = if flag { Ok(n) } else { Err(m) }
  match result { Ok(v) => log(v); Err(v) => log(v) }
  match result { Ok(v) => v; Err(v) => v }
}
fn captured(flag: Bool, n: Int, m: Int) -> Int {
  let result = if flag { Ok(n) } else { Err(m) }
  let read = fn() -> Int { match result { Ok(v) => v; Err(v) => v } }
  read()
}
fn observe(n: Int) -> Int { log("called"); n }
fn side_effects(flag: Bool, n: Int) -> Int {
  let result = if flag { Ok(observe(n)) } else { Err(n) }
  match result { Ok(v) => v; Err(v) => -v }
}
fn local_owner(flag: Bool, n: Int) -> Int {
  let outcome = if flag { let item = Label("local"); Ok(n) } else { Err(n) }
  match outcome { Ok(v) => v; Err(v) => -v }
}
fn fallback() -> Result[Int, Int] { Err(observe(7)) }
fn selected(flag: Bool, n: Int) {
  let first = if flag { fallback() } else { Ok(n) }
  let second = if flag { Ok(n) } else { fallback() }
  match first { Ok(v) => log(v); Err(v) => log(-v) }
  match second { Ok(v) => log(v); Err(v) => log(-v) }
}
let number = Ok(7)
match number { Ok(value) => log(value); Err(_) => log("unexpected") }
match Ok(Label("released")) {
  Ok(item) => consume(take item)
  Err(_) => log("unexpected")
}
log(boxed(false, 8, 9))
log(captured(true, 13, 14))
log(side_effects(false, 3))
log(side_effects(true, 4))
log(local_owner(true, 5))
selected(false, 4)
selected(true, 9)
"#,
        ),
        BTreeMap::new(),
        "7\nreleased\n9\n9\n13\n-3\ncalled\n4\nlocal\n5\ncalled\n4\n-7\ncalled\n-7\n9\n",
    );
    assert!(generated.contains("call ptr @pear_result("));
}

#[test]
fn scalar_result_payload_overflow_still_fails() {
    let entry = unit(
        "compact-result-overflow.pr",
        r#"
fn add(left: Int, right: Int) -> Int {
  let result = if left > 0 { Ok(left + right) } else { Err(left) }
  match result { Ok(n) => n; Err(n) => n }
}
log(add(9223372036854775807, 1))
"#,
    );
    let program = pear_checker::check(entry, BTreeMap::new());
    assert!(program.is_ok(), "{:#?}", program.diagnostics);
    let result = CheckResult {
        program,
        proofs: vec![],
        diagnostics: vec![],
        reused: vec![],
        repeated: vec![],
    };
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/backend-features")
        .join(format!("{}-compact-overflow", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let options = BuildOptions {
        target: Target::Jit,
        cache_dir: root.join("cache"),
        output: Some(root.join("program")),
        ..Default::default()
    };
    let jit = pear_backend::run(&result, &[], &options).unwrap();
    assert_ne!(jit.exit_code, 0);
    assert!(
        jit.stderr.to_lowercase().contains("overflow"),
        "{}",
        jit.stderr
    );
    let artifact = pear_backend::compile(
        &result,
        &BuildOptions {
            target: Target::Native,
            ..options
        },
    )
    .unwrap();
    let output = Command::new(artifact.path).output().unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .to_lowercase()
            .contains("overflow")
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn compact_scalar_results_run_on_wasm() {
    let entry = unit(
        "compact-result-wasm.pr",
        r#"
fn choose(flag: Bool, yes: Int, no: Int) -> Int {
  let result = if flag { Ok(yes) } else { Err(no) }
  match result { Ok(value) => value; Err(value) => value }
}
log(choose(true, 12, 34))
log(choose(false, 12, 34))
"#,
    );
    let program = pear_checker::check(entry, BTreeMap::new());
    assert!(program.is_ok(), "{:#?}", program.diagnostics);
    let result = CheckResult {
        program,
        proofs: vec![],
        diagnostics: vec![],
        reused: vec![],
        repeated: vec![],
    };
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/backend-features")
        .join(format!("{}-compact-wasm", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let options = BuildOptions {
        target: Target::Wasm,
        cache_dir: root.join("cache"),
        output: Some(root.join("program.wasm")),
        ..Default::default()
    };
    let artifact = pear_backend::compile(&result, &options).unwrap();
    let generated = fs::read_to_string(artifact.llvm_ir).unwrap();
    assert!(!generated.contains("call ptr @pear_result("));
    let host = std::env::var("PEAR_WASM_HOST").unwrap_or_else(|_| "wasmtime".into());
    let output = Command::new(host).arg(artifact.path).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "12\n34\n");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn annotated_callbacks_execute_with_arguments_and_results() {
    execute(
        unit(
            "callbacks.pr",
            r#"
fn apply[T, R](value: T, transform: fn(T) -> R) -> R { transform(value) }
fn show(n: Nat) -> String { "Count: " + n.to_string() }
fn change(mut n: Nat) { n += 1 }
fn update(f: fn(mut Nat) -> Unit) {
  var count = 1
  f(mut count)
  log(apply(count, show))
}
update(change)
let double: fn(Nat) -> Nat = fn(x: Nat) -> Nat { x * 2 }
log(double(3))
class Problem {}
fn checked(f: fn(Nat) -> String fails Problem) -> String fails Problem { try f(5) }
log(try checked(show))
fn refuse(n: Nat) -> String fails Problem { Err(Problem()) }
match checked(refuse) {
  Ok(text) => log(text)
  Err(error) => log("refused")
}
let selected = if false { refuse } else { show }
log(try selected(7))
scope {
  let task = spawn selected(8)
  log(try await task)
}
"#,
        ),
        BTreeMap::new(),
        "Count: 2\n6\nCount: 5\nrefused\nCount: 7\nCount: 8\n",
    );
}

#[test]
fn module_initializers_and_canonical_provider_aliases() {
    let constants = unit(
        "constants.pr",
        "module app.constants\nexport prototype value = 8",
    );
    let library = unit(
        "library.pr",
        r#"
module app.library
import app.constants as constants
export fn double() -> Nat { constants.value * 2 }
export effect Source { fn read() -> Int }
"#,
    );
    let entry = unit(
        "entry.pr",
        r#"
import app.library as library
import app.constants.{value}
class Provider { fn read() -> Int { 9 } }
log(library.double())
log(value)
provide library.Source = Provider() { log(library.Source.read()) }
"#,
    );
    execute(
        entry,
        [
            ("app.constants".into(), constants),
            ("app.library".into(), library),
        ]
        .into(),
        "16\n8\n9\n",
    );
}

#[test]
fn defaults_named_arguments_and_function_values() {
    execute(
        unit(
            "functions.pr",
            r#"
fn choose(value: Int = 4) -> Int { value }
fn order(left: Int, right: Int) -> Int { left * 10 + right }
fn global() -> Int { 99 }
fn shadow() -> Int {
  let global = fn() -> Int { 7 }
  global()
}
let callable = order
log(choose())
log(order(right: 2, left: 1))
log(callable(3, 4))
log(shadow())
log(())
log(18446744073709551615)
log("poire \"d'été\"\\")
"#,
        ),
        BTreeMap::new(),
        "4\n12\n34\n7\n()\n18446744073709551615\npoire \"d'été\"\\\n",
    );
}

#[test]
fn class_defaults_mutation_and_self_captures() {
    execute(
        unit(
            "fields.pr",
            r#"
class Counter {
  var value: Int = 2
  fn increment() { value += 1 }
  fn read() -> Int {
    let closure = fn() -> Int { value }
    closure()
  }
}
var counter = Counter()
counter.increment()
log(counter.read())
counter.value = 9
log(counter.read())
class Empty { construct() { return } }
let empty = Empty()
fn unit() { return }
unit()
"#,
        ),
        BTreeMap::new(),
        "3\n9\n",
    );
}

#[test]
fn closures_capture_free_names_across_control_flow_and_patterns() {
    execute(
        unit(
            "closure.pr",
            r#"
class Box { construct(value: Int) {} }
fn calculation(seed: Int) -> Int {
  let closure = fn(input: Int) -> Int {
    var total: Int = seed
    let pair = (1, 2)
    let (a, b) = pair
    let list = [1, 2]
    let mapping = {"x": input}
    let values = set{1, 2}
    prototype original = Box(2)
    let copied = original with { value: input }
    if input > 0 { total += input } else { total -= 1 }
    repeat 2 { total += 1 }
    while total < 10 { total += 1 }
    for item in list { log(item) }
    let selected = if input == 2 { total } else { seed }
    let nested = fn() -> Int { selected }
    let result = match Ok(nested()) {
      Ok(n) if n > 0 => n
      Ok(n) => seed
      Err(reason) => seed
    }

    match (true, false) { (true, false) => log("tuple"); _ => log("unexpected") }
    match true { true => log("literal"); false => log("unexpected") }
    result
  }
  closure(2)
}
log(calculation(3))
"#,
        ),
        BTreeMap::new(),
        "1\n2\ntuple\nliteral\n10\n",
    );
}

#[test]
fn thread_and_join_run_functions_closures_and_linear_results() {
    execute(
        unit(
            "thread.pr",
            r#"
import std.concurrency.{thread, join}
class Label {
  construct(name: String) {}
  destruct() { log(name) }
}
fn seven() -> Int { 7 }
fn make() -> Label { Label("result-dropped") }
fn loan() {
  let owner = Label("owner-dropped")
  scope {
    let task = try thread(fn() -> Nat { len(owner.name) })
    log(try join(task))
    let named = try thread(seven)
    log(try join(named))
    let literal = try thread(fn() -> Int { 8 })
    log(try join(literal))
    let result = try thread(make)
    let label = try join(result)
    log("joined")
  }
  log("scope-ended")
}
loan()
"#,
        ),
        BTreeMap::new(),
        "13\n7\n8\njoined\nresult-dropped\nscope-ended\nowner-dropped\n",
    );
}

#[test]
fn closures_keep_scoped_providers_and_nested_task_captures() {
    execute(
        unit(
            "closure-scopes.pr",
            r#"
effect Source { fn read() -> Int }
class Provider { fn read() -> Int { 6 } }
fn calculate(seed: Int) -> Int {
  let closure = fn() -> Int {
    provide Source = Provider() { log(Source.read()) }
    scope {
      let nested = fn() -> Int { seed }
      let task = spawn nested()
      log(await task)
    }
    if seed < 0 { return 0 }
    seed + 1
  }
  closure()
}
log(calculate(5))
"#,
        ),
        BTreeMap::new(),
        "6\n5\n6\n",
    );
}

#[test]
fn numeric_coercions_and_borrowed_parameter_defaults_execute() {
    execute(
        unit(
            "numeric-defaults.pr",
            r#"
fn choose(first: Int, second: Int = first) -> Int { second }
fn floating(value: Float) -> Float { value }
log(choose(4))
log(floating(4))
log(-9223372036854775808)
let large: Float = 18446744073709551615
log(large > 1000000000000000000.0)
let ignored = if false { log("not-run") }
log(1 < 2 < 3)
let signed:List[Int]=[1,2]
log(signed[0]-3)
"#,
        ),
        BTreeMap::new(),
        "4\n4\n-9223372036854775808\ntrue\ntrue\n-2\n",
    );
}

#[test]
fn generic_effects_preserve_live_callable_identity_and_global_values() {
    execute(
        unit(
            "generic-provider.pr",
            r#"
effect Echo {fn echo[T](take value:T)->T}
class Provider {fn echo[T](take value:T)->T {value}}
var global:Int=4
fn read()->Int {global}
provide Echo=Provider() {
  let callback=Echo.echo(take fn()->Int {read()})
  log(callback())
}
let selected=if true {global}else{-1}
log(selected)
"#,
        ),
        BTreeMap::new(),
        "4\n4\n",
    );
}

#[test]
fn builtin_function_values_fall_back_without_poisoning_the_jit_context() {
    execute(
        unit(
            "builtin-values.pr",
            r#"
import std.maths as maths
import std.maths.{abs}
let g=abs
log(g(-7))
let minimum=maths.min
log(minimum(-2,4))
"#,
        ),
        BTreeMap::new(),
        "7\n-2\n",
    );
}
