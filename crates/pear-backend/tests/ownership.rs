use pear_core::{
    SourceFile,
    contracts::{BuildOptions, CheckResult, ModuleUnit, Target},
};
use std::{collections::BTreeMap, fs, path::PathBuf, process::Command};

fn execute(source: &str, expected: &str) {
    let source = SourceFile::new("ownership-backend.pr", source);
    let program = pear_parser::parse(&source).unwrap();
    let program = pear_checker::check(ModuleUnit { source, program }, BTreeMap::new());
    assert!(program.is_ok(), "{:#?}", program.diagnostics);
    let result = CheckResult {
        program,
        proofs: vec![],
        diagnostics: vec![],
        reused: vec![],
        repeated: vec![],
    };
    let name = std::thread::current().name().unwrap_or("test").to_owned();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/backend-ownership")
        .join(format!("{}-{name}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let options = BuildOptions {
        target: Target::Jit,
        cache_dir: root.join("cache"),
        output: Some(root.join("program")),
        ..Default::default()
    };
    let jit = pear_backend::run(&result, &[], &options).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, expected);
    let options = BuildOptions {
        target: Target::Native,
        ..options
    };
    let artifact = pear_backend::compile(&result, &options).unwrap();
    let output = Command::new(artifact.path).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn try_moves_original_destructor_payload() {
    execute(
        r#"
class Problem { construct(message: String) {} }
class Label {
  construct(name: String) {}
  destruct() { log(name) }
}
fn make() -> Label fails Problem { return Label("Anjou") }
fn consume(take label: Label) {}
let x = try make()
log("before")
consume(take x)
log("after")
"#,
        "before\nAnjou\nafter\n",
    );
}

#[test]
fn constructor_takes_keep_one_owner() {
    execute(
        r#"
class Label {
  construct(name: String) {}
  destruct() { log(name) }
}
class Shelf { construct(take item: Label) {} }
let label = Label("shelf")
let shelf = Shelf(take label)
log("before")
"#,
        "before\nshelf\n",
    );
}

#[test]
fn match_and_task_outcomes_keep_original_identity() {
    execute(
        r#"
class Problem {}
class Label {
  construct(name: String) {}
  destruct() { log(name) }
}
fn make() -> Label { Label("task") }
fn result() -> Label fails Problem { Label("match") }
fn consume(take item: Label) {}
match result() {
  Ok(label) => consume(take label)
  Err(problem) => log("unexpected")
}
scope {
  let task = spawn make()
  let label = await task
  consume(take label)
  log("joined")
}
"#,
        "match\ntask\njoined\n",
    );
}

#[test]
fn ref_task_and_closure_captures_loan_linear_owners() {
    execute(
        r#"
class Label {
  construct(name: String) {}
  destruct() { log("drop") }
}
fn read(label: Label) { log(label.name) }
fn work() {
  let label = Label("loan")
  let closure = fn() { log(label.name) }
  closure()
  scope {
    let first = spawn read(label)
    await first
    let second = spawn closure()
    await second
  }
  log("done")
}
work()
"#,
        "loan\nloan\nloan\ndone\ndrop\n",
    );
}

#[test]
fn moved_collections_and_fields_release_each_owner_once() {
    execute(
        r#"
class Label {
  construct(name: String) {}
  destruct() { log(name) }
}
class Shelf { construct(take item: Label) {} }
fn consume(take value: Label) {}
let (first, second) = (Label("first"), Label("second"))
consume(take first)
consume(take second)
var items = [Label("list")]
consume(take items[0])
let shelf = Shelf(take Label("field"))
consume(take shelf.item)
var labels = {"key": Label("old")}
consume(take labels["key"])
labels["key"] = Label("new")
log("replaced")
"#,
        "first\nsecond\nlist\nfield\nold\nreplaced\nnew\n",
    );
}

#[test]
fn explicit_moves_and_nested_patterns_keep_single_owners() {
    execute(
        r#"
class Label {
  construct(name:String) {}
  destruct() {log(name)}
}
fn consume(take label:Label) {}
fn work() {
  let owner=Label("moved")
  consume(take owner)
  match Label("pattern") {bound=>consume(take bound)}
  let text = "morning"
  match text { name => log(name) }
  log(text)
}
match (1,(2,3)) {(one,(two,three))=>log(one+two+three);_=>log("wrong")}
work()
"#,
        "6\nmoved\npattern\nmorning\nmorning\n",
    );
}
