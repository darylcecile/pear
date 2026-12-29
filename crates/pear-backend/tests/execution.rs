use pear_core::{
    Diagnostic, SourceFile, Span,
    contracts::{BuildOptions, CheckResult, ModuleUnit, ProofResult, ProofStatus, Target},
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

#[path = "support/cli.rs"]
mod cli;
#[path = "support/ui.rs"]
mod ui;

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/backend-tests")
            .join(format!(
                "{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn options(&self, target: Target) -> BuildOptions {
        BuildOptions {
            target,
            cache_dir: self.0.join("cache"),
            output: Some(self.0.join(if target == Target::Wasm {
                "result.wasm"
            } else {
                "result"
            })),
            ..Default::default()
        }
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn checked(source: &str) -> CheckResult {
    let source = SourceFile::new("backend-test.pr", source);
    let program =
        pear_parser::parse(&source).unwrap_or_else(|errors| panic!("{errors:#?}\n{source:?}"));
    let program = pear_checker::check(ModuleUnit { source, program }, BTreeMap::new());
    assert!(program.is_ok(), "{:#?}", program.diagnostics);
    let proofs = pear_verifier::verify(&program, 100_000);
    let result = CheckResult {
        program,
        proofs,
        diagnostics: vec![],
        reused: vec![],
        repeated: vec![],
    };
    assert!(result.is_ok(), "{:#?}", result.proofs);
    result
}

fn native(result: &CheckResult, directory: &Directory) -> String {
    let artifact = pear_backend::compile(result, &directory.options(Target::Native)).unwrap();
    let ir = fs::read_to_string(artifact.llvm_ir).unwrap();
    assert!(
        ir.contains("define "),
        "LLVM IR contains no compiled functions"
    );
    let output = Command::new(&artifact.path).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

const FIBONACCI: &str = r#"
fn fib(n: Nat) -> Nat {
  var (a, b) = (0, 1)
  repeat n { (a, b) = (b, a + b) }
  return a
}
fn unused() -> Int { 928 }
log(fib(10))
"#;

#[test]
fn fibonacci_uses_native_code_in_all_three_modes() {
    let result = checked(FIBONACCI);
    let directory = Directory::new();
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, "55\n");
    assert_eq!(jit.compiled_functions, ["__main__.fib", "__pear_entry"]);
    assert!(jit.startup_seconds > 0.0);
    assert!(jit.execution_seconds > 0.0);
    assert_eq!(native(&result, &directory), "55\n");
    let artifact = pear_backend::compile(&result, &directory.options(Target::Wasm)).unwrap();
    assert_eq!(&fs::read(&artifact.path).unwrap()[..4], b"\0asm");
    let host = std::env::var_os("PEAR_WASM_HOST").unwrap_or_else(|| "wasmtime".into());
    let output = Command::new(host)
        .arg(&artifact.path)
        .output()
        .expect("a real WASI host is required");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "55\n");
    if let Some(evidence) = std::env::var_os("PEAR_BACKEND_EVIDENCE") {
        let evidence = Path::new(&evidence);
        fs::create_dir_all(evidence).unwrap();
        fs::copy(artifact.path, evidence.join("fibonacci.wasm")).unwrap();
        fs::copy(artifact.llvm_ir, evidence.join("fibonacci.ll")).unwrap();
        fs::write(evidence.join("execution.txt"), format!(
            "ORC: {}native: 55\nWASI: 55\nmaterialized: {:?}\nstartup_seconds: {}\nexecution_seconds: {}\n",
            jit.stdout, jit.compiled_functions, jit.startup_seconds, jit.execution_seconds
        )).unwrap();
    }
}

#[test]
fn orc_reuses_a_function_across_direct_and_callback_calls() {
    let directory = Directory::new();
    let mut options = directory.options(Target::Jit);
    options.optimize = 2;
    let direct_first = "log(order(1, 2))\nlog(callback(3, 4))";
    let callback_first = "log(callback(1, 2))\nlog(order(3, 4))";
    for calls in [direct_first, callback_first, direct_first] {
        let result = checked(&format!(
            "fn order(a: Int, b: Int) -> Int {{ a * 10 + b }}\nlet callback = order\n{calls}"
        ));
        let jit = pear_backend::run(&result, &[], &options).unwrap();
        assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
        assert_eq!(jit.stdout, "12\n34\n");
        assert_eq!(jit.compiled_functions, ["__main__.order", "__pear_entry"]);
    }
}

#[test]
fn compiled_programs_leave_out_code_they_cannot_reach() {
    let result = checked(
        r#"
effect Greeter { fn greet() -> String }
class Friend { fn greet() -> String { salute() } }
class Stranger { fn greet() -> String { "unused" } }
fn salute() -> String { "hello" }
fn unused() -> Int { 928 }
fn dead() -> Int { unused() }
provide Greeter = Friend() { log(Greeter.greet()) }
"#,
    );
    let directory = Directory::new();
    for target in [Target::Native, Target::Wasm] {
        let artifact = pear_backend::compile(&result, &directory.options(target)).unwrap();
        let source = fs::read_to_string(artifact.llvm_ir).unwrap();
        let kept = |name: &str| {
            let symbol: String = name.bytes().map(|byte| format!("{byte:02x}")).collect();
            source.lines().any(|line| {
                line.starts_with("define ") && line.contains(&format!("@pear_fn_{symbol}("))
            })
        };
        assert!(kept("__main__.Friend.greet") && kept("__main__.salute"));
        assert!(!kept("__main__.Stranger.greet") && !kept("__main__.unused"));
        assert!(!kept("__main__.dead"));
        let binary = fs::read(&artifact.path).unwrap();
        let contains = |text: &[u8]| binary.windows(text.len()).any(|part| part == text);
        assert!(!contains(b"std.net.NetError") && !contains(b"std.regex.RegexError"));
    }
    assert_eq!(native(&result, &directory), "hello\n");
}

#[test]
fn control_flow_recursion_implicit_returns_and_short_circuit() {
    let source = r#"
fn factorial(n: Int) -> Int {
  if n <= 1 { return 1 }
  n * factorial(n - 1)
}
fn choose(x: Int) -> Int {
  var n: Int = 0
  var result: Int = 0
  while n < x {
    n += 1
    if n == 2 { continue }
    if n == 5 { break }
    result += n
  }
  result
}
fn explode() -> Bool { log("not called"); true }
log(factorial(5))
log(choose(10))
log(false and explode())
log(true or explode())
log(false implies explode())
log(1 < 2 <= 3)
"#;
    let result = checked(source);
    let directory = Directory::new();
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, "120\n8\nfalse\ntrue\ntrue\ntrue\n");
    assert!(
        !jit.compiled_functions
            .iter()
            .any(|name| name.ends_with(".explode"))
    );
    assert_eq!(native(&result, &directory), jit.stdout);
}

#[test]
fn collections_closures_and_mutable_arguments() {
    let source = r#"
fn increment(mut value: Int) { value += 1 }
fn closure(base: Int) -> Int {
  let add = fn(x: Int) -> Int { base + x }
  add(3)
}
var number: Int = 6
increment(mut number)
log(number)
var items = [1, 2, 3]
items[1] = 8
var sum = 0
for item in items { sum += item }
log(sum)
let mapping = {"pear": 4}
log(mapping["pear"])
log(len(set{1, 1, 2}))
log(closure(9))
log(-3)
log(not false)
log(2 ** 3)
log(8 / 2)
log(8 % 3)
log(2.5 * 2.0)
"#;
    let result = checked(source);
    let directory = Directory::new();
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, "7\n12\n4\n2\n12\n-3\ntrue\n8\n4\n2\n5\n");
    assert_eq!(native(&result, &directory), jit.stdout);
}

#[test]
fn classes_methods_frozen_prototypes_and_independent_copies() {
    let source = r#"
class Label {
  construct(name: String, grams: Nat) { }
  fn bulk() -> Bool { grams >= 500 }
}
prototype small = Label("Anjou", 250)
let large = small with { grams: 750 }
log(large.bulk())
log(small.grams)
log("green pear".replace("green", "ripe"))
"#;
    let result = checked(source);
    let directory = Directory::new();
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, "true\n250\nripe pear\n");
    assert_eq!(native(&result, &directory), jit.stdout);
}

#[test]
fn refinements_results_and_typestate_guards() {
    let source = r#"
type Score = Int{ 0 <= self <= 100 }
fn passed(score: Score) -> Bool { score >= 80 }
state QuizAttempt {
  start Answering
  Answering on Submit(s: Score) -> Scored(s)
  Scored(s) on Continue if passed(s) -> Completed(s)
}
let attempt = QuizAttempt()
let scored = Submit(take attempt, 42)
match Continue(take scored) {
  Ok(done) => log("unexpected")
  Err(refused) => log("refused")
}
let valid = Score.check(86)
match valid { Ok(score) => log(passed(score)); Err(reason) => log(false) }
let invalid = Score.check(104)
match invalid { Ok(score) => log("unexpected"); Err(reason) => log("invalid") }
"#;
    let result = checked(source);
    let directory = Directory::new();
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, "refused\ntrue\ninvalid\n");
    assert_eq!(native(&result, &directory), jit.stdout);
}

#[test]
fn effects_try_and_provider_restore_use_real_recorded_values() {
    let directory = Directory::new();
    let recording = directory.0.join("recording.json");
    fs::write(
        &recording,
        r#"{"version":1,"calls":[
      {"effect":"std.files.Files","operation":"read","arguments":["not-a-live-file"],
       "result":{"Ok":"saved configuration"}}
    ]}"#,
    )
    .unwrap();
    let source = format!(
        r#"
import std.files.{{Files, FileError}}
fn readConfig(path: String) -> String uses Files fails FileError {{
  try Files.read(path)
}}
provide Files = Replay("{}") {{
  log(try readConfig("not-a-live-file"))
}}
log("restored")
"#,
        recording.display()
    );
    let result = checked(&source);
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, "saved configuration\nrestored\n");
    assert_eq!(native(&result, &directory), jit.stdout);
}

#[test]
fn tasks_materialize_functions_and_join_before_scope_exit() {
    let result = checked(
        r#"
fn successor(n: Nat) -> Nat { n + 1 }
scope {
  let a = spawn successor(20)
  let b = spawn successor(30)
  log(await a)
  log(await b)
}
fn enclosing(base: Nat) {
  let closure = fn(n: Nat) -> Nat { base + n }
  scope { let task = spawn closure(4); log(await task) }
}
enclosing(8)
log("joined")
"#,
    );
    let directory = Directory::new();
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, "21\n31\n12\njoined\n");
    assert_eq!(
        jit.compiled_functions
            .iter()
            .filter(|name| name.as_str() == "__main__.successor")
            .count(),
        1
    );
    assert_eq!(native(&result, &directory), jit.stdout);
}

#[test]
fn destructors_run_once_for_aliases_and_early_returns() {
    let result = checked(
        r#"
class Resource {
  destruct() { log("drop") }
}
fn early() -> Nat {
  let owner = Resource()
  let alias = owner
  if true { return 7 }
  0
}
log(early())
let owner = Resource()
let alias = owner
"#,
    );
    let directory = Directory::new();
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, "drop\n7\ndrop\n");
    assert_eq!(native(&result, &directory), jit.stdout);
}

#[test]
fn errors_propagate_without_double_wrapping_success() {
    let result = checked(
        r#"
class Problem { construct(message: String) {} }
fn risky(n: Int) -> Int fails Problem {
  if n < 0 { return Err(Problem("negative")) }
  n + 1
}
fn forward(n: Int) -> Int fails Problem { try risky(n) }
match forward(4) { Ok(value) => log(value); Err(problem) => log("unexpected") }
match forward(-1) { Ok(value) => log("unexpected"); Err(problem) => log(problem.message) }
"#,
    );
    let directory = Directory::new();
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, "5\nnegative\n");
    assert_eq!(native(&result, &directory), jit.stdout);
}

#[test]
fn checked_integer_overflow_is_an_execution_failure() {
    let result = checked(
        r#"
fn add(left: Int, right: Int) -> Int { left + right }
log(add(9223372036854775807, 1))
"#,
    );
    let directory = Directory::new();
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_ne!(jit.exit_code, 0);
    assert!(
        jit.stderr.to_lowercase().contains("overflow"),
        "{}",
        jit.stderr
    );
    let artifact = pear_backend::compile(&result, &directory.options(Target::Native)).unwrap();
    let native = Command::new(artifact.path).output().unwrap();
    assert!(!native.status.success());
    assert!(
        String::from_utf8_lossy(&native.stderr)
            .to_lowercase()
            .contains("overflow")
    );
}
#[test]
fn same_semantic_and_proof_gate_precedes_tool_discovery() {
    let mut result = checked("log(55)");
    let directory = Directory::new();
    result
        .program
        .diagnostics
        .push(Diagnostic::error("P200", "moved value", Span::default()));
    for target in [Target::Native, Target::Wasm, Target::Jit] {
        let options = directory.options(target);
        let errors = if target == Target::Jit {
            pear_backend::run(&result, &[], &options).unwrap_err()
        } else {
            pear_backend::compile(&result, &options).unwrap_err()
        };
        assert!(errors.iter().any(|d| d.code == "P200"));
        assert!(!options.output.unwrap().exists());
    }

    result.program.diagnostics.clear();
    for status in [ProofStatus::Violation, ProofStatus::Incomplete] {
        result.proofs = vec![ProofResult {
            name: "required".into(),
            status,
            states: 1,
            reachable: BTreeMap::new(),
            trace: vec![],
            reason: "gate case".into(),
            required: true,
            dependencies: vec![],
        }];
        assert!(pear_backend::run(&result, &[], &directory.options(Target::Jit)).is_err());
        assert!(pear_backend::compile(&result, &directory.options(Target::Native)).is_err());
        assert!(pear_backend::compile(&result, &directory.options(Target::Wasm)).is_err());
    }
}

#[test]
fn persistent_function_artifacts_reuse_fresh_checked_trees() {
    let directory = Directory::new();
    let options = directory.options(Target::Jit);
    let source = r#"
fn value() -> Nat { 3 }
fn caller() -> Nat {
  let add = fn(n: Nat) -> Nat { n + value() }
  add(2)
}
log(caller())
"#;
    let first = pear_backend::run(&checked(source), &[], &options).unwrap();
    assert_eq!(first.stdout, "5\n");
    let paths = || {
        let mut files = fs::read_dir(options.cache_dir.join("llvm-artifacts"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "bc"))
            .collect::<Vec<_>>();
        files.sort();
        files
    };
    let before = paths();
    let repeated = pear_backend::run(&checked(source), &[], &options).unwrap();
    assert_eq!(repeated.stdout, first.stdout);
    assert_eq!(
        paths(),
        before,
        "fresh NodeIds must not invalidate identical machine inputs"
    );
    let changed =
        pear_backend::run(&checked(&source.replace("{ 3 }", "{ 4 }")), &[], &options).unwrap();
    assert_eq!(changed.stdout, "6\n");
    assert!(paths().len() > before.len());
}

#[test]
fn invalid_options_and_output_paths_are_reported() {
    let result = checked("log(55)");
    let directory = Directory::new();
    let mut options = directory.options(Target::Native);
    options.optimize = 4;
    assert!(
        pear_backend::compile(&result, &options).unwrap_err()[0]
            .message
            .contains("optimization")
    );
    assert!(pear_backend::run(&result, &[], &options).is_err());
    options.optimize = 0;
    assert!(
        pear_backend::run(&result, &["before\0after".into()], &options).unwrap_err()[0]
            .message
            .contains("NUL")
    );
    options.target = Target::Jit;
    assert!(
        pear_backend::compile(&result, &options).unwrap_err()[0]
            .message
            .contains("use run")
    );
    options.target = Target::Native;
    options.cache_dir = directory.0.join("not-directory");
    fs::write(&options.cache_dir, "file").unwrap();
    assert!(pear_backend::compile(&result, &options).is_err());
}

#[test]
fn tool_failure_subprocess() {
    let Some(case) = std::env::var_os("PEAR_BACKEND_TOOL_CASE") else {
        return;
    };
    let errors = pear_backend::discover_toolchain(case == "wasm").unwrap_err();
    assert!(errors.iter().all(|diagnostic| diagnostic.code == "P500"));
}

#[test]
fn absent_and_incompatible_tools_return_diagnostics() {
    let directory = Directory::new();
    let executable = std::env::current_exe().unwrap();
    for (variable, value, case) in [
        ("PEAR_CLANG", "/nonexistent/pear-clang", "native"),
        ("PEAR_CLANG", "/usr/bin/false", "native"),
        ("PEAR_LLVM_LIBRARY", "/nonexistent/libLLVM.so", "native"),
        ("PEAR_WASM_LD", "/nonexistent/wasm-ld", "wasm"),
        ("PEAR_WASI_SYSROOT", directory.0.to_str().unwrap(), "wasm"),
    ] {
        let output = Command::new(&executable)
            .args(["--exact", "tool_failure_subprocess", "--nocapture"])
            .env("PEAR_BACKEND_TOOL_CASE", case)
            .env(variable, value)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{variable}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
