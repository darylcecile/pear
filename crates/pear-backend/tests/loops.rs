use pear_core::{
    SourceFile,
    contracts::{BuildOptions, CheckResult, ModuleUnit, Target},
};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

struct Outcome {
    success: bool,
    stdout: String,
    stderr: String,
}

fn checked(source: &str) -> CheckResult {
    let source = SourceFile::new("loops.pr", source);
    let program = pear_parser::parse(&source).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let program = pear_checker::check(ModuleUnit { source, program }, BTreeMap::new());
    assert!(program.is_ok(), "{:#?}", program.diagnostics);
    CheckResult {
        program,
        proofs: vec![],
        diagnostics: vec![],
        reused: vec![],
        repeated: vec![],
    }
}

fn workspace() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/backend-loops")
        .join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
}

/// Tasks need threads, which the WASI host does not supply.
fn jit_output(source: &str) -> String {
    let root = workspace();
    let options = BuildOptions {
        target: Target::Jit,
        cache_dir: root.join("cache"),
        ..Default::default()
    };
    let output = pear_backend::run(&checked(source), &[], &options).unwrap();
    fs::remove_dir_all(root).unwrap();
    assert_eq!(output.exit_code, 0, "{}", output.stderr);
    output.stdout
}

/// Run one program with the JIT, natively and with a WASI host.
fn outcomes(source: &str) -> Vec<Outcome> {
    let result = checked(source);
    let root = workspace();
    fs::create_dir_all(&root).unwrap();
    let options = |target, name: &str| BuildOptions {
        target,
        cache_dir: root.join("cache"),
        output: Some(root.join(name)),
        ..Default::default()
    };
    let jit = pear_backend::run(&result, &[], &options(Target::Jit, "jit")).unwrap();
    let mut outcomes = vec![Outcome {
        success: jit.exit_code == 0,
        stdout: jit.stdout,
        stderr: jit.stderr,
    }];
    let host = std::env::var_os("PEAR_WASM_HOST").unwrap_or_else(|| "wasmtime".into());
    for (target, name) in [(Target::Native, "program"), (Target::Wasm, "program.wasm")] {
        let artifact = pear_backend::compile(&result, &options(target, name)).unwrap();
        let mut command = if target == Target::Wasm {
            let mut command = Command::new(&host);
            command.arg(&artifact.path);
            command
        } else {
            Command::new(&artifact.path)
        };
        let output = command.output().unwrap();
        outcomes.push(Outcome {
            success: output.status.success(),
            stdout: String::from_utf8(output.stdout).unwrap(),
            stderr: String::from_utf8(output.stderr).unwrap(),
        });
    }
    fs::remove_dir_all(root).unwrap();
    outcomes
}

fn prints(source: &str, expected: &str) {
    for outcome in outcomes(source) {
        assert!(outcome.success, "{}", outcome.stderr);
        assert_eq!(outcome.stdout, expected);
    }
}

fn faults(source: &str, stdout: &str, message: &str) {
    for outcome in outcomes(source) {
        assert!(!outcome.success, "{source}");
        assert_eq!(outcome.stdout, stdout);
        assert!(outcome.stderr.contains(message), "{}", outcome.stderr);
    }
}

#[test]
fn scalar_records_keep_copies_and_class_mutations_distinct() {
    prints(
        r#"
struct Size(columns: Nat, rows: Nat = columns)
prototype Size {
  fn area() -> Nat { columns * self.rows }
  fn read() -> Nat { let get = fn() -> Nat { rows }; get() }
}
struct Label(text: String)
class Plan { construct(size: Size, title: Label) {} }
class Panel {
  construct(width: Nat, height: Nat = width) {}
  fn area() -> Nat { width * self.height }
  fn grow() { width += 1 }
}
fn larger(size: Size) -> Size { size with { columns: size.columns + 1 } }
fn choose(flag: Bool, size: Size = Size(3)) -> Size {
  return if flag { larger(size) } else { size }
}
fn snapshot(ref label: Label) -> Label { let copy = label; copy }
fn preview(ref size: Size) -> Size {
  prototype current = size
  log(current.area())
  match current.columns { 0 => Size(1); _ => current }
}
fn wider(panel: Panel) -> Panel { panel with { width: panel.width + 1 } }
fn replace(mut panel: Panel) { panel = Panel(3) }
fn measure(n: Nat) -> Nat {
  prototype edge = n
  var screen = Size(edge)
  let before = screen
  repeat n { screen = larger(screen) }
  let screens: List[Size] = [before, larger(screen), screen]
  log(len(screens))
  var total = screens[1].columns + len(screens)
  for item in screens { prototype sample = item; total += sample.area() }
  total
}
fn show() {
  let original = Panel(2)
  let alias = original
  var next = wider(alias)
  next.grow()
  log(next.area())
  log(original.area())
  replace(mut next)
  log(next.area())
  let apply = wider
  var panels = [original, apply(next)]
  panels[0].width = 10
  for item in panels { log(item.area()) }
  log(original.area())
  var plan = Plan(Size(7), Label("before"))
  let size = plan.size
  let title = snapshot(ref plan.title)
  plan.size = Size(8)
  plan.title = Label("after")
  let snapshots = [size, plan.size]
  let read = fn() -> Nat { size.rows + snapshots[1].rows }
  log((read(), title.text, plan.title.text))
  var titles = [title]
  let first = titles[0]
  titles[0] = Label("changed")
  log(first.text)
  let apply_size = choose
  log((choose(true).area(), apply_size(false, size).read()))
  preview(ref size)
  log(preview(Size(0)).rows)
}
log(measure(2))
show()
var saved = Plan(Size(9), Label("saved"))
let old = saved.title
saved.title = Label("new")
log(old.text)
"#,
        "3\n30\n8\n4\n9\n20\n12\n4\n(15, before, after)\nbefore\n(12, 7)\n49\n0\n1\nsaved\n",
    );
}

#[test]
fn scalar_records_check_bounds_and_arithmetic() {
    for (index, message) in [(1, "index out of bounds"), (0, "overflow")] {
        faults(
            &format!(
                "struct Size(n: Nat)\nfn update(index: Nat) -> Nat {{
                   let sizes = [Size(18446744073709551615)]
                   let current = sizes[index]
                   let next = current with {{ n: current.n + 1 }}
                   next.n
                 }}\nlog(update({index}))"
            ),
            "",
            message,
        );
    }
}

#[test]
fn range_loops_count_without_a_list() {
    prints(
        r#"
import std.data
fn bound(n: Int) -> Int { log("bound " + n.to_string()); n }
fn main() {
  for i in data.range(bound(1), bound(3)) { log(i) }
  for i in data.range(3, 3) { log("empty") }
  for i in data.range(4, -4) { log("reversed") }
  for i in data.range(9223372036854775805, 9223372036854775807) { log(i) }
  for i in data.range(-9223372036854775808, 9223372036854775807) {
    if i > -9223372036854775806 { break }
    if i == -9223372036854775807 { continue }
    log(i)
  }
  var kept: List[Int] = [0, 0]
  for i in data.range(-1, 1) { let copy = i; kept[1] = copy }
  log(kept)
}
main()
for i in data.range(0, 2) { log(i - 1) }
"#,
        "bound 1\nbound 3\n1\n2\n9223372036854775805\n9223372036854775806\n\
         -9223372036854775808\n-9223372036854775806\n[0, 0]\n-1\n0\n",
    );
}

#[test]
fn string_and_bytes_loops_visit_each_element_once() {
    prints(
        r#"
import std.builder as builder
var output = builder.create()
fn line(n: Nat) -> String { log(n); n.to_string() }
fn total(text: String) -> Nat {
  var sum: Nat = 0
  for byte in text.bytes() { sum += byte }
  sum
}
fn main() {
  for c in "aé🍐" { log(c + "|" + len(c).to_string()) }
  for c in "" { log("empty") }
  var text = "ab"
  for c in text { if len(text) < 4 { text = text + "é" }
    log(c) }
  let bytes = "é!".bytes()
  for byte in bytes { log(byte) }
  log(total("AB"))
  log(total(""))
  for n in [2, 5] {
    builder.append(mut output, line(n))
    builder.append_bytes(mut output, "!".bytes())
  }
  log(try builder.to_text(output))
}
main()
"#,
        "a|1\né|1\n🍐|1\na\nb\né\né\n195\n169\n33\n131\n0\n2\n5\n2!5!\n",
    );
}

#[test]
fn map_loops_yield_entries_in_insertion_order() {
    prints(
        r#"
import std.data
fn main() {
  var stock: Map[String, List[Nat]] = {"pear": [3], "fig": [1, 2]}
  stock["plum"] = []
  for (name, counts) in stock { log(name + " " + len(counts).to_string()) }
  for entry in {7: "seven"} { log(entry) }
  for (name, counts) in stock {
    if name == "pear" { stock["kiwi"] = [9]; stock["fig"] = [] }
    log(name + " " + len(counts).to_string())
  }
  let none: Map[String, Nat] = {}
  for (name, count) in none { log("empty") }
}
main()
"#,
        "pear 1\nfig 2\nplum 0\n(7, seven)\npear 1\nfig 0\nplum 0\nkiwi 1\n",
    );
}

#[test]
fn list_loops_follow_changes_to_the_list() {
    prints(
        r#"
class Point { construct(x: Int, y: Int) {} }
fn main() {
  var numbers = [1, 2, 3]
  for n in numbers { if n == 1 { numbers = [7, 8, 9, 10] }
    log(n) }
  var shrinking = [1, 2, 3]
  for n in shrinking { shrinking = [4]
    log(n) }
  var points = [Point(1, 2), Point(3, 4)]
  for p in points { points[0] = Point(50, 50); points[1] = Point(9, 9)
    log(p.x) }
  let names = ["pear", "fig"]
  var kept = ""
  for name in names { kept = name }
  log(kept)
  for (n, name) in [(1, "one"), (2, "two")] { log(name + n.to_string()) }
  var sum = 0
  for row in [[1, 2], [3]] { for n in row { sum += n } }
  log(sum)
}
main()
"#,
        "1\n8\n9\n10\n1\n1\n9\nfig\none1\ntwo2\n6\n",
    );
}

#[test]
fn direct_calls_recheck_a_global_moved_by_a_later_argument() {
    faults(
        r#"
var saved: List[Int] = [4]
fn store(mut receiver: List[Int], n: Int) { receiver[0] = n }
fn drain(take rows: List[Int]) -> Int { 6 }
fn move_out() -> Int { drain(take saved) }
store(mut saved, if true { log(42); move_out() } else { -7 })
"#,
        "42\n",
        "global does not exist or was moved",
    );
}

#[test]
fn failed_direct_calls_drop_the_arguments_they_took() {
    faults(
        r#"
class Label {
  construct(name: String) {}
  destruct() { log("drop " + name) }
}
fn divide(n: Nat) -> Nat { 1 / n }
fn consume(take first: Label, n: Nat, take second: Label) { log("consumed") }
fn main() {
  let first = Label("first")
  let second = Label("second")
  consume(take first, divide(0), take second)
  log("after")
}
main()
"#,
        "drop first\ndrop second\n",
        "zero divisor",
    );
}

#[test]
fn cancelled_tasks_stop_loops_and_direct_calls() {
    for body in [
        "for i in data.range(0, 9223372036854775807) { let n = i }",
        "while true { step(1) }",
    ] {
        let output = jit_output(&format!(
            r#"
import std.data
class Problem {{ construct(message: String) {{}} }}
class Label {{
  construct(name: String) {{}}
  destruct() {{ log("drop " + name) }}
}}
fn step(n: Nat) -> Nat {{ n + 1 }}
fn endless() {{
  let label = Label("task")
  {body}
}}
fn refuse() -> Nat fails Problem {{ return Err(Problem("stop")) }}
fn group() fails Problem {{ scope {{ let loop = spawn endless(); let error = spawn refuse() }} }}
match group() {{ Ok(_) => log("ok"); Err(problem) => log(problem.message) }}
"#
        ));
        assert!(output.ends_with("stop\n"), "{output}");
    }
}

#[test]
fn unboxed_arithmetic_keeps_every_check() {
    for body in [
        "fn f(a: Int, b: Int) -> Int { a + b }\nlog(f(9223372036854775807, 1))",
        "fn f(a: Int, b: Int) -> Int { a / b }\nlog(f(-9223372036854775808, -1))",
        "fn f(a: Nat, b: Nat) -> Nat { a - b }\nlog(f(1, 2))",
        "fn f(a: Float, b: Float) -> Float { a / b }\nlog(f(1.0, 0.0))",
        "var n: Nat = 1\nn -= 2\nlog(n)",
    ] {
        faults(body, "", "arithmetic overflow, zero divisor");
    }
    prints(
        "let small: Int = 1 + 2\nlog(small - 5)\nlog(-7 / 2)\nlog(-7 % 3)\nlog(2 ** 62)\n\
         fn less(a: Float, b: Float) -> Bool { a < b }\nlog(less(1, 1.5))\n\
         log(9223372036854775807 < 9223372036854775808)",
        "-2\n-3\n-1\n4611686018427387904\ntrue\ntrue\n",
    );
}

#[test]
fn unit_functions_keep_the_result_of_a_failed_group() {
    let source = r#"
class Problem { construct(message: String) {} }
fn refuse() -> Int { try Err(Problem("stop")) }
fn group() { scope { let task = spawn refuse() } }
fn outer() { group() }
fn pass(value: Unit) -> Unit { value }
log(outer())
log(pass(group()))
"#;
    let output = jit_output(source);
    assert_eq!(output.matches("Err(").count(), 2, "{output}");
}

#[test]
fn loops_copy_an_element_that_the_body_can_change() {
    prints(
        r#"
class Point { var x: Int = 0
  fn set(n: Int) { x = n } }
class Line { var head: Point = Point()
  var tags: List[String] = [] }
class Tree { construct(name: String, children: List[Tree]) {} }
effect Vault { fn touch(n: Int) }
class Memory {
  var items: List[List[Int]] = [[1], [2]]
  fn touch(n: Int) { items = [[n], [n, 1]] }
  fn reset() -> List[Int] { items = [[4], [4, 1]]; [4, 1] }
  fn each() { items = [[1], [2]]
    for x in items { self.touch(7)
      log(x) } }
}
fn bump(mut row: List[Int]) { row[0] = 99 }
fn pick() -> Nat { log("pick"); 1 }
fn names(tree: Tree) -> String {
  var all = "" + tree.name + ":"
  for child in tree.children { all += names(child) }
  all
}
fn main() {
  let rows: List[List[Int]] = [[1], [2]]
  for row in rows { var copy: List[Int] = [5]
    copy = row
    bump(mut copy)
    log((row, copy)) }
  var first = Line()
  first.head.set(4)
  var lines = [first, Line()]
  for line in lines { let head = line.head
    lines[0] = Line()
    lines[1].head = Point()
    lines[1].head.x = 8
    log((head.x, line.head.x)) }
  log(names(Tree("a", [Tree("b", []), Tree("c", [Tree("d", [])])])))
  var left: List[List[Int]] = [[1], [2]]
  var right: List[List[Int]] = [[3], [4]]
  for row in left { (left, right) = (right, left)
    log(row) }
  for row in rows { match row { inner => log(inner) } }
  var memory = Memory()
  memory.each()
  for x in memory.items { memory.touch(5)
    log(x) }
  provide Vault = memory { for x in memory.items { Vault.touch(3)
    log(x) } }
  memory.items = [[0], [8, 9]]
  for n in memory.items[pick()] { memory.touch(6)
    log(n) }
  log(memory.items[1] == memory.reset())
}
main()
"#,
        "([1], [99])\n([2], [99])\n(4, 4)\n(8, 8)\na:b:c:d:\n[1]\n[4]\n[1]\n[2]\n\
         [1]\n[7, 1]\n[7]\n[5, 1]\n[5]\n[5, 1]\npick\n8\n1\ntrue\n",
    );
}

#[test]
fn unboxed_values_pass_through_every_expression_form() {
    prints(
        r#"
fn pick(flag: Bool, n: Int = 4) -> Int { return if flag { n } else { -n } }
fn named(text: String) -> Nat { match text { "one" => 1; "two" => 2; _ => 0 } }
fn size(n: Nat) -> String { match n { 0 => "none"; 1 => "one"; _ => "many" } }
fn same(a: String, b: String) -> Bool { a == b }
fn sign(n: Int) -> Int { if n < 0 { return -1 }
  if n == 0 { return 0 }
  1 }
fn main() {
  log(pick(true))
  log(pick(false, 6))
  log(pick(n: 2, flag: true))
  log((named("one"), named("two"), named("three")))
  log((size(0), size(1), size(9)))
  let word = "pear"
  log((word == "pear", "fig" == word, word != "pear", same(word, "pear"), word < "plum"))
  log(("ea" in word, 3 in [1, 2], not (2 in [1, 2])))
  let bytes = word.bytes()
  log(bytes[0] + bytes[3])
  let numbers: List[Int] = [4, 5, 6]
  var total: Int = 0
  var index: Nat = 0
  while index < len(numbers) { total += numbers[index]
    index += 1 }
  log(total)
  total *= 2
  total -= 1
  log((total, total % 4, sign(-3), sign(0), sign(8)))
  log(1 < 2 and not (3 < 2) or false)
  log(0 < index <= 3)
  let picked = match (index, word) { (3, "pear") => 10; _ => 20 }
  log(picked)
  repeat index { total += 1 }
  log(total)
  var pair = (1, "a")
  let (n, text) = pair
  log(text + n.to_string())
  let float: Float = 2
  log(float * 1.5)
}
main()
"#,
        "4\n-6\n2\n(1, 2, 0)\n(none, one, many)\n(true, false, false, true, true)\n\
         (true, false, false)\n226\n15\n(29, 1, -1, 0, 1)\ntrue\ntrue\n10\n32\na1\n\
         3\n",
    );
    faults(
        "fn main() { let bytes = \"ab\".bytes()\n log(bytes[1])\n let last = bytes[2]\n log(last) }\nmain()",
        "98\n",
        "index out of bounds",
    );
}

#[test]
fn awaited_numbers_can_be_used_unboxed() {
    let source = r#"
fn half(n: Int) -> Int { n / 2 }
var sum: Int = 0
scope { let a = spawn half(10)
  let b = spawn half(20)
  sum = (await a) + (await b) }
log(sum)
"#;
    assert_eq!(jit_output(source), "15\n");
}
