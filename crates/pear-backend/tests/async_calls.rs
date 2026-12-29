use pear_core::{
    SourceFile,
    contracts::{BuildOptions, CheckResult, ModuleUnit, Target},
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Once,
};

fn fixture(text: &str) -> (CheckResult, PathBuf) {
    let source = SourceFile::new("async-calls.pr", text);
    let program = pear_parser::parse(&source).unwrap();
    let program = pear_checker::check(ModuleUnit { source, program }, BTreeMap::new());
    assert!(program.is_ok(), "{:#?}", program.diagnostics);
    let result = CheckResult {
        proofs: pear_verifier::verify(&program, 100_000),
        program,
        diagnostics: vec![],
        reused: vec![],
        repeated: vec![],
    };
    assert!(result.is_ok(), "{:#?}", result.proofs);
    // Cargo can put dependency libraries in separate hashed build directories.
    static SCHEDULER: Once = Once::new();
    SCHEDULER.call_once(|| {
        let mut build = Command::new(env!("CARGO"));
        build.args(["build", "--locked", "-j3", "-p", "pear-scheduler", "--lib"]);
        if !cfg!(debug_assertions) {
            build.arg("--release");
        }
        assert!(build.status().unwrap().success());
    });
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/backend-async")
        .join(format!(
            "{}-{}",
            std::process::id(),
            std::thread::current().name().unwrap()
        ));
    fs::create_dir_all(&root).unwrap();
    (result, root)
}

fn run_all(text: &str, expected: &str) {
    let (result, root) = fixture(text);
    let options = |target, file: &str| BuildOptions {
        target,
        optimize: match target {
            Target::Jit => 0,
            Target::Native => 3,
            Target::Wasm => 2,
        },
        debug: target == Target::Native,
        output: Some(root.join(file)),
        cache_dir: root.join("cache"),
        ..Default::default()
    };
    let jit = pear_backend::run(&result, &[], &options(Target::Jit, "jit")).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, expected);
    assert_eq!(jit.stderr, "");
    for (target, file) in [(Target::Native, "program"), (Target::Wasm, "program.wasm")] {
        let artifact = pear_backend::compile(&result, &options(target, file)).unwrap();
        let mut command = if target == Target::Wasm {
            let host = std::env::var_os("PEAR_WASM_HOST").unwrap_or_else(|| "wasmtime".into());
            let mut command = Command::new(host);
            command.arg(artifact.path);
            command
        } else {
            let mut command = Command::new(artifact.path);
            command.env("PEAR_WORKERS", "1");
            command
        };
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{target:?}: {output:?}");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            expected,
            "{target:?}"
        );
        assert_eq!(String::from_utf8(output.stderr).unwrap(), "", "{target:?}");
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn file_reads_cancel_only_when_the_error_leaves_the_body() {
    let (result, root) = fixture(
        r#"
import std.files.{read, Files, FileError}
import std.concurrency as work

fn display(title_path: String, author_path: String) uses Files {
  let title = async read(title_path)
  let author = async read(author_path)
  match await title { Ok(text) => log(text); Err(_) => log("Untitled") }
  match await author { Ok(text) => log(text); Err(_) => log("Unknown author") }
}
display("title.txt", "author.txt")
display("missing-title", "author.txt")
display("title.txt", "missing-author")
display("missing-title", "missing-author")

fn gated(path: String, gate: work.Lock) -> String uses Files fails FileError, work.ConcurrencyError {
  try work.acquire(gate)
  try work.release(gate)
  try read(path)
}
fn author_first(title_path: String) uses Files fails FileError, work.ConcurrencyError {
  let gate = try work.lock()
  try work.acquire(gate)
  let title = async gated(title_path, gate)
  let author = async read("missing-author")
  match await author {
    Ok(_) => log("unexpected author")
    Err(_) => {
      let fresh = async read("author.txt")
      log("retry: " + try await fresh)
    }
  }
  try work.release(gate)
  log(try await title)
  log(try await author)
}
class Receipt {
  construct() {}
  destruct() { log("author stopped") }
}
fn held_author(gate: work.Lock, take receipt: Receipt) -> String uses Files fails FileError, work.ConcurrencyError {
  try gated("author.txt", gate)
}
fn title_first(gate: work.Lock) uses Files fails FileError, work.ConcurrencyError {
  let author = async held_author(gate, take Receipt())
  let title = async read("invalid-title")
  log(try await title)
  log(try await author)
}
let first = async author_first("title.txt")
match await first { Ok(_) => log("unexpected success"); Err(e) => log(e) }
let both = async author_first("invalid-title")
match await both { Ok(_) => log("unexpected success"); Err(e) => log(e) }
let gate = try work.lock()
try work.acquire(gate)
let second = async title_first(gate)
match await second { Ok(_) => log("unexpected success"); Err(e) => log(e) }
try work.release(gate)
"#,
    );
    fs::write(root.join("title.txt"), "The Moon").unwrap();
    fs::write(root.join("author.txt"), "Mia").unwrap();
    fs::write(root.join("invalid-title"), [0xff]).unwrap();
    let options = BuildOptions {
        output: Some(root.join("read")),
        cache_dir: root.join("cache"),
        ..Default::default()
    };
    let artifact = pear_backend::compile(&result, &options).unwrap();
    // The author cannot pass the gate. Only cancellation lets its owner join.
    let timeout = if cfg!(target_os = "macos") {
        "gtimeout"
    } else {
        "timeout"
    };
    let output = Command::new(timeout)
        .arg("15s")
        .arg(artifact.path)
        .current_dir(&root)
        .env("PEAR_WORKERS", "1")
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(output.stderr, b"");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        concat!(
            "The Moon\nMia\nUntitled\nMia\nThe Moon\nUnknown author\nUntitled\nUnknown author\n",
            "retry: Mia\nThe Moon\nstd.files.FileError{message: No such file or directory}\n",
            "retry: Mia\nstd.files.FileError{message: file is not valid UTF-8}\n",
            "author stopped\nstd.files.FileError{message: file is not valid UTF-8}\n",
        )
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn async_provider_consumes_its_argument_once() {
    run_all(
        r#"
class Ticket {
  construct(name: String) {}
  destruct() { log("drop " + name) }
}
class Full {}
class Closed {}
effect Admission {
  fn admit(take ticket: Ticket) -> Nat
  fn forward[T](take value: T) -> T
  fn reserve(seats: Nat) -> Nat fails Full, Closed
}
class Desk {
  fn forward[T](take value: T) -> T { value }
  fn reserve(seats: Nat) -> Nat fails Full {
    if seats > 2 { return Err(Full()) }
    2 - seats
  }
  fn admit(take ticket: Ticket) -> Nat {
    log(ticket.name)
    len(ticket.name)
  }
}
let reserve = Admission.reserve
provide Admission = Desk() {
  let entry = async Admission.admit(take Ticket("Alex"))
  log(await entry)
  let name = await async Admission.forward(take "Mia")
  let ticket = await async Admission.forward(take Ticket(name))
  let admit = Admission.admit
  let next = async admit(take ticket)
  log(await next)
  match await async reserve(3) { Ok(n) => log(n); Err(_) => log("full") }
  log(try await async reserve(1))
}
"#,
        "Alex\ndrop Alex\n4\nMia\ndrop Mia\n3\nfull\n1\n",
    );
}

#[test]
fn calls_resume_with_live_records_and_the_original_provider() {
    run_all(
        r#"
import std.temporal as time
struct Pair(left: Nat, right: Nat)
fn depth() -> Nat { log("argument"); 256 }
fn sum(n: Nat) -> Nat fails time.TimeError {
  let pair = Pair(n, 7)
  if n == 0 { try time.sleep(1); return pair.right }
  let rest = try sum(n - 1)
  rest + pair.left
}
fn calculate(n: Nat) -> Nat fails time.TimeError {
  log("started")
  let callback = sum
  let work = async callback(n)
  let answer = try await work
  answer + try callback(0)
}
let job = async calculate(depth())
log(try await job)
log(try await job)

effect Score { fn read() -> Nat }
class Board {
  construct(seed: Nat) {}
  fn read() -> Nat {
    var n = seed
    repeat 512 { n += 1 }
    n
  }
}
let board = await async Board(8)
let score = async board.read()
log(await score)
provide Score = Board(9) {
  let provided = async Score.read()
  log(await provided)
}

fn work() -> Nat { 1 }
fn answer(job: Task[Nat] = async work()) -> Nat { 42 }
struct Number(value: Nat = await async work())
log(answer())
log(await async answer())
log(Number().value)
fn discount() -> Nat { log("discount"); 25 }
fn quote(cents: Nat, off: Nat = await async discount()) -> Nat { cents - off }
let cost = quote
log(await async quote(100))
log(await async cost(off: 10, cents: 75))
"#,
        "argument\nstarted\n32910\n32910\n520\n521\n42\n42\n1\ndiscount\n75\n65\n",
    );
}

#[test]
fn a_callback_reached_only_inside_a_task_can_suspend_in_a_guard() {
    run_all(
        r#"
import std.temporal as time
fn allowed(n: Nat) -> Bool fails time.TimeError {
  try time.sleep(1)
  log(n)
  n > 1
}
fn select(check: fn(Nat) -> Bool fails time.TimeError) -> String fails time.TimeError {
  let choices = ("first", "second")
  match choices {
    (first, _) if try check(1) => first
    (_, second) if try check(2) => second
    _ => "neither"
  }
}
log(try await async select(allowed))
"#,
        "1\n2\nsecond\n",
    );
}

#[test]
fn only_errors_leaving_the_body_or_left_unobserved_fail_the_group() {
    run_all(
        r#"
class Problem { construct(message: String) {} }
fn fail(message: String) -> Int fails Problem { Err(Problem(message)) }
fn seven() -> Int { 7 }
fn recover() -> Int {
  let first = async fail("first")
  let second = async fail("second")
  let saved = await second
  let next = async seven()
  match await first { Ok(n) => log(n); Err(e) => log(e.message) }
  match saved { Ok(n) => log(n); Err(e) => log(e.message) }
  await next
}
fn early() -> Int fails Problem {
  let child = async fail("implicit")
  return 1
}
fn written() -> Int fails Problem {
  scope { async fail("explicit") }
  2
}
fn propagate() -> Int fails Problem {
  let ignored = async fail("ignored")
  let observed = async fail("propagated")
  try await observed
}
let handled = async recover()
log(await handled)
match early() { Ok(n) => log(n); Err(e) => log(e.message) }
let scoped = async written()
match await scoped { Ok(n) => log(n); Err(e) => log(e.message) }
let failed = async propagate()
match await failed { Ok(n) => log(n); Err(e) => log(e.message) }
"#,
        "first\nsecond\n7\nimplicit\nexplicit\npropagated\n",
    );
}

#[test]
fn returned_result_data_does_not_cancel_or_fail_a_group() {
    run_all(
        r#"
class Problem { construct(message: String) {} }
fn work() { log("done") }
fn data() -> Result[Nat, String] {
  async work()
  Err("data")
}
fn silent() -> Result[Nat, String] { Err("value") }
class Source { fn item() -> Result[Nat, String] { Err("method") } }
fn ignore() -> Nat {
  let source = Source()
  let named = silent
  let message = "closure"
  let callback = fn() -> Result[Nat, String] { Err(message) }
  async data()
  async source.item()
  async named()
  async callback()
  async Err("ignored data")
  42
}
fn wrapped() -> Result[Nat, String] fails Problem {
  scope { async work(); return Err("inner") }
}
fn use(f: fn() -> Result[Nat, String] fails Problem) fails Problem {
  match try f() { Ok(n) => log(n); Err(s) => log(s) }
  let child = async f()
  match try await child { Ok(n) => log(n); Err(s) => log(s) }
}
match data() { Ok(n) => log(n); Err(s) => log(s) }
let exposed = async data()
match await exposed { Ok(n) => log(n); Err(s) => log(s) }
let job = async ignore()
log(await job)
match try wrapped() { Ok(n) => log(n); Err(s) => log(s) }
let nested = async wrapped()
match try await nested { Ok(n) => log(n); Err(s) => log(s) }
try use(silent)
try use(wrapped)
let count = async len("pear")
let found = async Ok(await count)
let missing = async Err("not found")
match await found { Ok(n) => log(n); Err(_) => log("unexpected") }
match await missing { Ok(_) => log("unexpected"); Err(reason) => log(reason) }
"#,
        concat!(
            "done\ndata\ndone\ndata\ndone\n42\ndone\ninner\ndone\ninner\n",
            "value\nvalue\ndone\ninner\ndone\ninner\n",
            "4\nnot found\n",
        ),
    );
}

#[test]
fn implicit_and_explicit_joins_finish_before_releasing_borrowed_owners() {
    run_all(
        r#"
class Note {
  construct(message: String) {}
  destruct() { log("drop " + message) }
}
fn show(note: Note) { log(note.message) }
fn increment(mut n: Nat) { n += 1 }
fn temporary() {
  if true { let pending = async show(Note("short")) }
}
fn owner() -> Nat {
  var n: Nat = 41
  scope { async increment(mut n) }
  if n == 42 {
    let note = Note("once")
    let display = fn() { show(note) }
    let pending = async display()
    return n
  }
  0
}
let task = async owner()
log(await task)
temporary()
"#,
        "once\ndrop once\n42\nshort\ndrop short\n",
    );
}
