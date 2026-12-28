use pear_checker::{check, load_modules, lower_views};
use pear_core::{
    SourceFile,
    ast::*,
    contracts::{CheckedProgram, ModuleUnit},
};
use std::collections::BTreeMap;
use std::{fs, path::PathBuf};

fn unit(text: &str) -> ModuleUnit {
    let source = SourceFile::new("views.pr", text);
    let program = pear_parser::parse(&source)
        .unwrap_or_else(|errors| panic!("parse failed for {text}:\n{errors:#?}"));
    ModuleUnit { source, program }
}

fn accepts(text: &str) -> CheckedProgram {
    let result = check(unit(text), BTreeMap::new());
    assert!(result.is_ok(), "{text}\n{:#?}", result.diagnostics);
    result
}

fn rejects(text: &str, code: &str) {
    let result = check(unit(text), BTreeMap::new());
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == code && d.span.file == "views.pr"),
        "expected {code} for {text}\n{:#?}",
        result.diagnostics
    );
}

#[test]
fn todos() {
    accepts(
        r#"
import std.data as data
import std.ui as ui
class Todo {
  var done: Bool = false
  construct(id: Nat, name: String) {}
}
view Todos(mut todos: List[Todo]) {
  var draft = ""
  Column(gap: 12) {
    Heading("My todos")
    Row(gap: 8) {
      Input(mut draft, label: "New todo", hint: "What next?")
      Button("Add", on_click: fn() {
        let id = len(todos)
        data.append(mut todos, Todo(id, draft))
        draft = ""
      })
    }
    for todo at i in mut todos by todo.id {
      Row(gap: 8) {
        Checkbox(mut todo.done, label: todo.name)
        Button("Remove", on_click: fn() { data.remove(mut todos, i) })
      }
    }
    if len(todos) == 0 { Text("All done!") }
  }
}
var todos: List[Todo] = []
try ui.run("Todos", view { Todos(mut todos) })
"#,
    );
}

#[test]
fn slots_and_actions_are_scoped_and_forwardable() {
    accepts(
        r#"
view Card(title: String, content: View, footer: View) {
  Column() { Heading(title)
    content()
    footer()
  }
}
view Stepper(mut value: Nat, on_limit: Action) {
  Button("+", on_click: fn() {
    if value == 10 { on_limit() } else { value += 1 }
  })
}
view Wrapper(mut n: Nat, done: Action, content: View) {
  Card("Number", content: content, footer: view {
    Stepper(mut n, on_limit: done)
  })
}
view App() {
  var n = 0
  Wrapper(mut n, done: fn() { n = 0 }) {
    Text(n.to_string())
  }
}
"#,
    );
    for text in [
        "view Bad(content: View) { let saved = content }",
        "view Bad(on_click: Action) { on_click() }",
        "view Bad(content: View) { Button(\"x\", on_click: fn() { content() }) }",
        "view Bad() { Text(\"x\") { Text(\"wrong\") } }",
        "view Bad() { Button(\"x\", on_click: view {}) }",
    ] {
        rejects(text, "P614");
    }
}

#[test]
fn borrows_are_checked_by_the_ordinary_checker() {
    let pair = "view Pair(mut a: String, mut b: String) { Input(mut a, label: \"A\")\nInput(mut b, label: \"B\") }\n";
    accepts(&format!(
        "{pair}view App(mut a: String, mut b: String) {{ Pair(mut a, mut b) }}"
    ));
    rejects(
        &format!("{pair}view App(mut s: String) {{ Pair(mut s, mut s) }}"),
        "P204",
    );
    rejects(
        "view App(mut s: String) { Input(s, label: \"Name\") }",
        "P202",
    );
    rejects(
        "view App(s: String) { Input(mut s, label: \"Name\") }",
        "P202",
    );
}

#[test]
fn implicit_calls_invalidate_rows_of_a_global_list() {
    for action in [
        "let c = Reset()",
        "Clear()",
        "repeat 1 { let c = Clear()\nbreak }",
        "provide Change = Provider() { Change.clear() }",
    ] {
        let source = format!(
            r#"
var fruits = ["Anjou", "Bosc"]
class Reset {{ construct() {{ fruits = [] }} }}
class Clear {{ destruct() {{ fruits = [] }} }}
effect Change {{ fn clear() }}
class Provider {{ fn clear() {{ fruits = [] }} }}
view Basket() {{
  for item in mut fruits by item {{
    Button("Remove " + item, on_click: fn() {{
      {action}
      log(item)
    }})
  }}
}}
"#
        );
        let result = check(unit(&source), BTreeMap::new());
        let start = source.rfind("item").unwrap();
        assert!(
            result.diagnostics.iter().any(|diagnostic| {
                diagnostic.code == "P204"
                    && diagnostic.span.file == "views.pr"
                    && diagnostic.span.start.offset == start
                    && diagnostic.span.end.offset == start + "item".len()
            }),
            "expected P204 at the final `item` in:\n{source}\n{:#?}",
            result.diagnostics
        );
    }
}

#[test]
fn build_is_pure_but_actions_can_change_values() {
    accepts(
        "view App(mut count: Nat) { if true { var tmp = 0\ntmp += 1 }\nButton(\"+\", on_click: fn() { count += 1 }) }",
    );
    for text in [
        "view App(mut n: Nat) { n += 1 }",
        "view App() { var n = 0\nn += 1 }",
        "var n = 0\nview App() { n += 1 }",
        "var n = 0\nfn change() { n += 1 }\nfn indirect() { change() }\nview App() { indirect() }",
        "fn change(mut n: Nat) { n += 1 }\nview App(mut n: Nat) { change(mut n) }",
        "import std.data as data\nview App(mut xs: List[Nat]) { for x at i in mut xs { data.remove(mut xs, i) } }",
        "var n = 0\nfn change() { n += 1 }\nview App() { let invoke = change\nColumn() { invoke() } }",
        "var n = 0\nfn change() { n += 1 }\nfn indirect() { let invoke = fn() { change() }\ninvoke() }\nview App() { indirect() }",
        "class Counter { var n: Nat = 0\nfn increment() { n += 1 } }\nview App(mut count: Counter) { count.increment() }",
    ] {
        rejects(text, "P610");
    }
    accepts(
        "fn title(n: Nat) -> String { n.to_string() }\nview App() { let show = title\nText(show(4)) }",
    );
}

#[test]
fn row_borrows_follow_branches_and_loop_edges() {
    let app = |handler: &str| {
        format!(
            r#"
class Group {{ var count: Nat = 0
  construct(members: List[String], others: List[String]) {{}} }}
fn change(mut items: List[String]) {{}}
fn check_items(mut items: List[String]) -> Bool {{ false }}
fn choose_index(mut groups: List[Group]) -> Nat {{ 0 }}
fn rename(mut items: List[String]) -> String {{ "new" }}
fn show(a: String, b: String) {{ log(a + b) }}
view App(mut groups: List[Group], choose: Bool) {{
  for group in mut groups {{
    for member at i in mut group.members {{
      Button("Edit", on_click: fn() {{ {handler} }})
    }}
  }}
}}"#
        )
    };
    accepts(&app(
        "change(mut group.others)\nif choose { change(mut group.members) } else { member = \"Ada\" }",
    ));
    accepts(&app(
        "if choose { change(mut group.members)\nreturn }\nlog(member)",
    ));
    accepts(&app(
        "match choose { true if check_items(mut group.members) => {}, true => {}, false => { log(member) } }",
    ));
    accepts(&app("show(member + \"!\", rename(mut group.members))"));
    accepts(&app("log(member == \"Ada\" == rename(mut group.members))"));
    accepts(&app(
        "let m = {\"first\": member + \"!\", rename(mut group.members): \"last\"}",
    ));
    accepts(&app(
        "var out = [0, 0]\n(out[choose_index(mut groups)], out[1]) = (group.count, 1)",
    ));
    for stale in [
        "if choose { change(mut group.members) }\nlog(member)",
        "groups = []\nmember = \"Ada\"",
        "repeat 2 { log(member)\nchange(mut group.members) }",
        "while member == \"Ada\" { change(mut group.members)\ncontinue }",
        "match choose { _ if check_items(mut group.members) => {}, _ => { log(member) } }",
        "match 1.0 { 1 if check_items(mut group.members) => { return }, 1.0 => { member = \"Ada\" }, _ => {} }",
        "match check_items(mut group.members) { true => {}, false => {} }\nlog(member)",
        "match member { _ if check_items(mut group.members) => {}, name => { log(name) } }",
        "match member { name if check_items(mut group.members) => { log(name) }, _ => {} }",
        "group.members[choose_index(mut groups)] = \"Ada\"",
        "log(group.members[choose_index(mut groups)])",
        "log(member + rename(mut group.members))",
        "show(member, rename(mut group.members))",
        "log(member == rename(mut group.members))",
        "let names = [member, rename(mut group.members)]",
        "let pair = (member, rename(mut group.members))",
        "let names = set {member, rename(mut group.members)}",
        "let m = {member: rename(mut group.members)}",
        "let m = {\"first\": rename(mut group.members), member + \"!\": \"last\"}",
        "let rows = [group, Group([choose_index(mut groups).to_string()], [])]",
        "let copy = group with { members: [choose_index(mut groups).to_string()] }",
        "let copy = Group([], []) with { members: group.members, others: [choose_index(mut groups).to_string()] }",
        "var out = [\"\"]\nout[choose_index(mut groups)] = member",
        "var out = [\"\"]\nout[choose_index(mut groups)] += member + \"!\"",
        "match choose { true if check_items(mut group.members) => {}, _ if check_items(mut group.members) => {}, false => { log(member) }, _ => {} }",
    ] {
        let result = check(unit(&app(stale)), BTreeMap::new());
        assert!(
            result.diagnostics.iter().any(|d| d.code == "P204"
                && d.message == "This row is no longer valid. Use it before changing, taking or mutably borrowing its list."),
            "{stale}\n{:#?}", result.diagnostics
        );
    }
    rejects(
        "view Edit(mut xs: List[String], done: Action) { Button(\"Save\", on_click: done) }\nview App(mut xs: List[String]) { for x in mut xs { Edit(mut xs, done: fn() { log(x) }) } }",
        "P204",
    );
}

#[test]
fn a_forwarded_action_is_terminal_on_its_path() {
    let app = |handler: &str| {
        format!(
            "view Child(ok: Action, cancel: Action, choose: Bool) {{ Button(\"Go\", on_click: fn() {{ {handler} }}) }}"
        )
    };
    accepts(&app("if choose { ok() } else { cancel() }"));
    accepts(&app("if choose { ok()\nreturn }\ncancel()"));
    for handler in [
        "ok()\ncancel()",
        "if choose { ok() }\nlog(1)",
        "repeat 1 { ok()\nreturn }",
    ] {
        rejects(&app(handler), "P614");
    }
}

#[test]
fn layout_exits_report_the_user_statement() {
    for exit in ["return", "break", "continue"] {
        let source = format!("view App() {{ repeat 2 {{ Column() {{ {exit} }} }} }}");
        let result = check(unit(&source), BTreeMap::new());
        assert!(
            result.diagnostics.iter().any(
                |d| d.code == "P615" && &source[d.span.start.offset..d.span.end.offset] == exit
            ),
            "{:#?}",
            result.diagnostics
        );
    }
    accepts("view App() { Column() { repeat 3 { if true { continue }\nbreak } } }");
}

#[test]
fn required_widget_arguments_and_decorative_canvas() {
    rejects(
        "view App() { var s = \"\"\nInput(mut s, hint: \"Search\") }",
        "P101",
    );
    let canvas = |args: &str| {
        format!(
            "import std.ui as ui\nview App(ornamental: Bool) {{ Canvas(20, 30, draw: fn(mut p: ui.Painter) {{}}{args}) }}"
        )
    };
    accepts(&canvas(", decorative: true"));
    accepts(&canvas(", decorative: ornamental, label: \"Artwork\""));
    rejects(&canvas(", decorative: ornamental"), "P614");
    rejects(&canvas(""), "P614");
}

#[test]
fn effect_declarations_apply_to_actions_only() {
    let effect = "effect Report { fn report() }\nfn note() { Report.report() }\n";
    accepts(&format!(
        "{effect}view App() uses Report {{ Button(\"+\", on_click: fn() {{ note() }}) }}"
    ));
    rejects(
        &format!("{effect}view App() uses Report {{ note() }}"),
        "P610",
    );
    rejects(
        &format!("{effect}view App() {{ Button(\"+\", on_click: fn() {{ note() }}) }}"),
        "P619",
    );
}

#[test]
fn state_survives_early_exits_and_cannot_escape() {
    let result = accepts(
        r#"
view App(mut items: List[Nat]) {
  var count = 0
  for item at i in mut items by item {
    if item == 0 { continue }
    if i > 8 { break }
    Button("+", on_click: fn() { count += 1
      if count == 5 { return }
    })
  }
  var name = ""
  Input(mut name, label: "Name")
}
"#,
    );
    assert!(result.symbols.values().any(|v| v == "std.ui.keep"));
    rejects(
        "view App() { var n = 1\nButton(\"+\", on_click: fn() { let n = 3\nreturn }) }",
        "P613",
    );
    rejects(
        "view App() { var n = 1\nButton(\"+\", on_click: fn() { n = try Ok(2) }) }",
        "P615",
    );
    rejects(
        "fn consume(take xs: List[Nat]) {}\nview App() { var xs = [1]\nButton(\"x\", on_click: fn() { consume(take xs) }) }",
        "P201",
    );
}

#[test]
fn lazy_rows_cached_views_and_manual_roots() {
    accepts(
        "import std.ui as ui\nvar n = 0\nvar window = try ui.test(view { Column() { Button(\"+\", on_click: fn() { n += 1 }) } })\nui.close(mut window)",
    );
    rejects(
        "import std.ui as ui\nfn label() -> String { log(1)\n\"title\" }\nvar window = try ui.test(view { Text(label()) })",
        "P610",
    );
    let result = accepts(
        r#"
import std.ui as kit
cached view Label(n: Nat) { Text(n.to_string()) }
view App(nums: List[Nat]) {
  LazyColumn(row_height: 24) {
    for n in nums by n { Label(n) }
  }
}
var window = try kit.test(view { App([1,2,3]) })
kit.draw(mut window, view { App([4,5]) })
kit.close(mut window)
"#,
    );
    for name in ["std.ui.rows", "std.ui.reuse", "std.ui.pass"] {
        assert!(result.symbols.values().any(|v| v == name));
    }
    rejects("cached view Bad(mut n: Nat) {}", "P612");
    rejects("cached view Bad(on_click: Action) {}", "P612");
    rejects(
        "view Bad() { LazyColumn(row_height: 24) { Text(\"no loop\") } }",
        "P616",
    );
    rejects(
        "view Items[T](xs: List[T]) { for x in xs by x { Text(\"x\") } }\nview App() { Items([false]) }",
        "P616",
    );
    rejects(
        "view App(xs: String) { for x at i in xs { Text(x) } }",
        "P616",
    );
    rejects(
        "view App(xs: List[String]) { for x in mut xs { Text(x) } }",
        "P202",
    );
    rejects(
        "var count = 0\nfn read() -> Nat { count }\nview Child() { Text(read().to_string()) }\ncached view App() { Child() }",
        "P612",
    );
    rejects(
        "import std.ui as ui\nview Child[T](v: T) { var xs = [v] }\nfn redraw[T](mut window: ui.Ui, v: T) { ui.draw(mut window, view { Child(v) }) }",
        "P617",
    );
}

#[test]
fn imports_recursion_and_local_names() {
    let entry =
        unit("import widgets as w\nfn Text(n: Nat) {}\nview App() { Text(1)\nw.Card[Nat](1, 0) }");
    let widget = unit(
        "module widgets\nexport view Card[T](n: T, depth: Nat) { if depth > 0 { Card(n, depth - 1) }\nText(\"done\") }",
    );
    let result = check(entry, BTreeMap::from([("widgets".into(), widget)]));
    assert!(result.is_ok(), "{:#?}", result.diagnostics);
    assert!(result.symbols.values().any(|s| s == "__main__.Text"));
    assert!(result.symbols.values().any(|s| s == "std.ui.Text"));
}

#[test]
fn lowering_is_idempotent_and_hidden_operations_are_not_callable() {
    for text in [
        "fn view(x: Nat) -> Nat { x }\nlet n = view(2)",
        "view App() { Text(\"ok\") }",
    ] {
        let mut entry = unit(text);
        let mut modules = BTreeMap::new();
        let original = entry.clone();
        lower_views(&mut entry, &mut modules).unwrap();
        if text.starts_with("fn") {
            assert_eq!(entry, original);
            assert!(modules.is_empty());
        }
        assert!(
            !entry
                .program
                .statements
                .iter()
                .any(|s| matches!(s.kind, StmtKind::View(_)))
        );
        let lowered = entry.clone();
        lower_views(&mut entry, &mut modules).unwrap();
        assert_eq!(lowered, entry);
    }
    rejects("import std.ui as gui\nlet leak = gui.restore", "P618");
    rejects("view App() {}\nlet raw = App", "P618");
    rejects("import std.ui.{ restore }\nlet leak = restore", "P618");
    rejects(
        "import std.ui as ui\nvar s = ui.signal(1)\ns = s with { version: 0 }",
        "P618",
    );
    rejects("import std.ui as ui\nlet token = ui.Action(7)", "P618");
}

#[test]
fn ui_examples_lower_and_check() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut paths: Vec<_> = fs::read_dir(root.join("examples/ui"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "pr"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty());
    for path in paths {
        let source = SourceFile::new(
            path.strip_prefix(&root).unwrap().to_string_lossy(),
            fs::read_to_string(&path).unwrap(),
        );
        let program = pear_parser::parse(&source).unwrap();
        let mut entry = ModuleUnit { source, program };
        let mut modules = load_modules(&entry, &[root.join("examples/ui")]).unwrap();
        lower_views(&mut entry, &mut modules).unwrap();
        let result = check(entry, modules);
        assert!(
            result.is_ok(),
            "{}: {:#?}",
            path.display(),
            result.diagnostics
        );
    }
}

#[test]
fn accepted_view_shapes() {
    let mut failures = vec![];
    for source in [
        // Saved data can contain classes, results and typestate fields.
        "class Box[T] { construct(value: T) {} }\nview App() { var data = (Box([1]), Ok(2)) }",
        "state Form { start Empty\nEmpty on Fill(name: String) -> Filled(name) }\nview App() { var form = Form() }",
        "state Form { start Empty\nEmpty on Fill(name: String) -> Filled(name) }\nfn filled() -> Form { Fill(take Form(), \"Ana\") }\nview App() { var form = filled() }",
        "fn title() -> String { \"Hello\" }\nview App() { var label = title }",
        "cached view Empty() {}\ncached view Label(name: String, count: Nat) { Text(name + count.to_string()) }\nview App() { Empty()\nLabel(\"Pears\", 2) }",
        "import std.ui as ui\ncached view Label(count: ui.Signal[Nat]) { Text(count.get().to_string()) }\nview App() { var count = ui.signal(1)\nLabel(count) }",
        "import std.ui.{ View, Action }\nview Panel(content: View, done: Action) { content()\nButton(\"Done\", on_click: done) }",
        "import std.ui as ui\nview Panel(content: ui.View) { content() }\nview App(name: String = \"Hello\") { Panel() { Text(name) } }",
        // View lowering must also walk ordinary declarations in the same module.
        "view App() {}\nprototype String { fn size(extra: Nat = 0) -> Nat { return len(self) + extra } }\nprototype label = \"Hello\"\nclass Box { var n: Nat = 0\nconstruct(value: Nat = 1) {}\ndestruct() { log(n) } }\nlet box = Box()",
        "view App() { Button(\"Go\", on_click: fn() { scope { repeat 2 { continue }\nwhile false { break }\nfor n in [1] { log(n) } } }) }",
        "effect Report { fn note() }\nview App() { Button(\"Go\", on_click: fn() { provide Report = Replay(\"notes\") { Report.note() } }) }",
        "fn value() -> Nat { 1 }\nview App() { Button(\"Go\", on_click: fn() { scope { let task = spawn value()\nlog(await task) } }) }",
        "view App(names: List[String]) { for name in names { if name == \"\" { continue }\nText(name)\nbreak } }",
        "view App() { for n at i in [1, 2] by n { Text(i.to_string()) } }",
        "view App() { scope { var count = 0\ncount += 1\nText(count.to_string()) } }",
        "view App() { let names = {\"first\": \"Ana\"}\nlet selected = set {1, 2}\nlet limits = (0, 1)\nText(names[\"first\"]) }",
        "view App(show: Bool) { if show { return } else { return } }",
        "view App(show: Bool) { match show { true => { return }, false => { return } } }",
        // Inline roots must close their own pass, not the surrounding function.
        "import std.ui as ui\nvar n = 0\nvar window = try ui.test(content: view { Column() { repeat 2 { Button(\"Go\", on_click: fn() { n += 1\nreturn }) } } })\nui.draw(ui: mut window, content: view { Text(n.to_string()) })\nui.close(mut window)",
        "import std.ui as ui\ntry ui.run(title: \"Hello\", content: view { Text(\"Hello\") })",
        "import std.ui as ui\nview App() { Canvas(10, 10, \"Art\", fn(mut p: ui.Painter) {}, false) }",
    ] {
        let result = check(unit(source), BTreeMap::new());
        if !result.is_ok() {
            failures.push(format!("{source}\n{:#?}", result.diagnostics));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn lazy_rows_accept_branching_and_multiple_children() {
    for body in [
        "Text(name)",
        "Text(name)\nText(\"Guest\")",
        "let label = name + \"!\"\nText(label)",
        "if name == \"\" { Text(\"Guest\") } else { Text(name) }",
        "if name != \"\" { Text(name) }",
        "scope { var label = \"Guest\"\nlabel = name + \"\"\nText(label) }",
        "scope { Text(name) }",
        "match name { \"\" => { Text(\"Guest\") }, other => { Text(other) } }",
        "match name { \"\" => {}, other => { Text(other) } }",
        "match name { other if other != \"\" => { Text(other) }, _ => { Text(\"Guest\") } }",
        "Text(if name == \"\" { \"Guest\" } else { name })",
        "Text((if name == \"\" { \"Guest\" } else { name }) + \"!\")",
        "let label = if name == \"\" { \"Guest\" } else { name }\nText(label)",
        "let label = match name { \"\" => \"Guest\", other => other }\nText(label)",
        "let Text = fn(value: String) {}\nText(name)",
        "for letter in [name] { Text(letter) }",
        "if name == \"\" { continue }\nText(name)\nbreak",
        "Label(name)",
        "content()",
        "let label = if name == \"\" { content() } else { Text(name) }",
        "scope { var n = 0\nn = if name == \"\" { content()\n1 } else { 2 }\nText(n.to_string()) }",
        "if name == \"\" { scope { content() } } else { Text(name) }",
        "match name { \"\" => { content() }, other => { Text(other) } }",
        "let show = fn(value: String) {}\nshow(name)",
        "Label(if name == \"\" { \"Guest\" } else { name })",
    ] {
        accepts(&format!(
            "view Label(name: String) {{ Text(name) }}\nview App(names: List[String], content: View) {{\nLazyColumn(row_height: 24) {{ for name in names {{ {body} }} }}\n}}"
        ));
    }
}

#[test]
fn rejected_views_report_the_user_source() {
    let cases = [
        ("view App() {\nview Child() {}\n}", "P611", 2),
        ("view App(take name: String) {}", "P611", 1),
        ("view App(mut content: View) {}", "P611", 1),
        ("view App(content: View = view {}) {}", "P614", 1),
        ("view App() {\nvar (a, b) = (1, 2)\n}", "P613", 2),
        (
            "view App() {\nvar names = []\nButton(\"Go\", on_click: fn() { names = [\"Ana\"] })\n}",
            "P101",
            3,
        ),
        ("view App() {\nvar name = missing\n}", "P613", 2),
        (
            "state Form { start Empty\nEmpty on Fill(name: String) -> Filled(name) }\nview App() {\nvar form = Form()\nButton(\"Save\", on_click: fn() { form = Fill(take form, \"Ana\") })\n}",
            "P613",
            4,
        ),
        (
            "view App(name: String) {\nvar label = fn() -> String { name }\n}",
            "P613",
            2,
        ),
        (
            "view App(task: Task[Nat]) {\nvar saved = task\n}",
            "P613",
            2,
        ),
        (
            "import std.ui as ui\nview App(window: ui.Ui) {\nvar saved = window\n}",
            "P613",
            3,
        ),
        (
            "view App() {\nvar count = 1\nButton(\"Go\", on_click: fn() { count = \"one\" })\n}",
            "P101",
            3,
        ),
        (
            "cached view App() {\nvar name = \"\"\nInput(mut name, label: \"Name\")\n}",
            "P612",
            3,
        ),
        (
            "cached view App() {\nButton(\"Go\", on_click: fn() {})\n}",
            "P612",
            2,
        ),
        (
            "cached view Label[T](value: T) {}\nview App() {\nLabel(fn() {})\n}",
            "P612",
            3,
        ),
        ("view App() {\nreturn 1\n}", "P615", 2),
        (
            "view App() {\nButton(\"Go\", on_click: fn() { return 1 })\n}",
            "P615",
            2,
        ),
        (
            "view App() {\nButton(\"Go\", on_click: fn() { break })\n}",
            "P102",
            2,
        ),
        (
            "view App() {\nButton(\"Go\", on_click: fn() { continue })\n}",
            "P102",
            2,
        ),
        (
            "view App() {\nButton(\"Go\", on_click: fn() { Text(\"wrong\") })\n}",
            "P614",
            2,
        ),
        (
            "view App() {\nlet content = view { Text(\"wrong\") }\n}",
            "P614",
            2,
        ),
        (
            "fn plain() {}\nview App() {\nplain() { Text(\"wrong\") }\n}",
            "P614",
            3,
        ),
        ("view App(content: View) {\ncontent(1)\n}", "P614", 2),
        ("view App(content: View) {\ncontent[Nat]()\n}", "P614", 2),
        (
            "view App(content: View) {\ncontent() { Text(\"wrong\") }\n}",
            "P614",
            2,
        ),
        (
            "view App(done: Action) {\nButton(\"Go\", on_click: fn() { let value = done() })\n}",
            "P614",
            2,
        ),
        (
            "view App() {\nButton(\"Go\", on_click: fn(n: Nat) {})\n}",
            "P614",
            2,
        ),
        (
            "view App() {\nButton(\"Go\", on_click: fn() -> Nat { 1 })\n}",
            "P614",
            2,
        ),
        (
            "effect Report { fn note() }\nview App() {\nprovide Report = Replay(\"notes\") {}\n}",
            "P610",
            3,
        ),
        (
            "fn work() {}\nview App() {\nlet task = spawn work()\n}",
            "P610",
            3,
        ),
        (
            "view App(task: Task[Nat]) {\nlet value = await task\n}",
            "P610",
            2,
        ),
        (
            "view App(mut names: List[String]) {\nfor name in mut names {\nlet names = []\n}\n}",
            "P613",
            3,
        ),
        (
            "view App(names: List[String]) {\nfor name at name in names {}\n}",
            "P616",
            2,
        ),
        ("view App() {\nfor name in mut [\"Ana\"] {}\n}", "P616", 2),
        (
            "view App() {\nButton(\"Go\", on_click: fn() { for n at i in [1] {} })\n}",
            "P616",
            2,
        ),
        ("view App() {\nLazyColumn(row_height: 24)\n}", "P616", 2),
        (
            "view App() {\nLazyColumn() { for n in [1] { Text(\"one\") } }\n}",
            "P616",
            2,
        ),
        (
            "view App() {\nLazyColumn(row_height: 24) { Text(\"one\")\nText(\"two\") }\n}",
            "P616",
            2,
        ),
        (
            "view App() {\nLazyColumn(row_height: 24) { for (a, b) in [(1, 2)] {} }\n}",
            "P616",
            2,
        ),
        (
            "view App() {\nfor n in [1] by true { Text(\"one\") }\n}",
            "P616",
            2,
        ),
        ("view App() {\nInput(\"\", hint: \"Name\")\n}", "P101", 2),
        (
            "import std.ui as ui\nview App() {\nCanvas(10, 10, label: \"Art\")\n}",
            "P101",
            3,
        ),
        (
            "import std.ui as ui\nview App() {\nCanvas(10, 10, label: \" \", draw: fn(mut p: ui.Painter) {})\n}",
            "P614",
            3,
        ),
        (
            "import std.ui as ui\nview App() {\nCanvas(10, 10, label: \"Art\", draw: mut painter)\n}",
            "P614",
            3,
        ),
        (
            "import std.ui as ui\nview App() {\nCanvas(10, 10, label: \"Art\", draw: fn(mut p: ui.Painter) {}, draw: fn(mut p: ui.Painter) {})\n}",
            "P614",
            3,
        ),
        (
            "import std.ui as ui\nui.run(\"Hello\", view { Text(\"Hello\") })",
            "P617",
            2,
        ),
        (
            "import std.ui as ui\nlet window = try ui.run(\"Hello\", view { Text(\"Hello\") })",
            "P617",
            2,
        ),
        (
            "import std.ui as ui\ntry ui.test(view { Text(\"Hello\") })",
            "P617",
            2,
        ),
        (
            "import std.ui as ui\nlet window = ui.test(view { Text(\"Hello\") })",
            "P617",
            2,
        ),
        (
            "import std.ui as ui\ntry ui.run[Nat](\"Hello\", view { Text(\"Hello\") })",
            "P617",
            2,
        ),
        (
            "import std.ui as ui\ntry ui.run(view { Text(\"Hello\") })",
            "P617",
            2,
        ),
        (
            "import std.ui as ui\ntry ui.run(\"Hello\", body: view { Text(\"Hello\") })",
            "P617",
            2,
        ),
        (
            "import std.ui as ui\ntry ui.run(\"Hello\", take view { Text(\"Hello\") })",
            "P617",
            2,
        ),
        (
            "import std.ui as ui\ntry ui.run(view { Text(\"Hello\") }, \"Hello\")",
            "P617",
            2,
        ),
        (
            "import std.ui as ui\ntry ui.run(\"Hello\", view {})",
            "P617",
            2,
        ),
        (
            "import std.ui as ui\ntry ui.run(\"Hello\", view { let name = \"Hello\" })",
            "P617",
            2,
        ),
        (
            "import std.ui as ui\ntry ui.run(\"Hello\", view { 1 })",
            "P617",
            2,
        ),
        (
            "import std.ui as ui\nfn nothing() {}\ntry ui.run(\"Hello\", view { nothing() })",
            "P617",
            3,
        ),
        (
            "import std.ui as ui\nlet show = fn() {}\ntry ui.run(\"Hello\", view { show() })",
            "P617",
            3,
        ),
        (
            "import std.ui as ui\nview App(name: String) {}\ntry ui.run(\"Hello\", view { App(take \"Ana\") })",
            "P611",
            3,
        ),
        (
            "import std.ui as ui\ntry ui.run(name: \"Hello\", content: view { Text(\"Hello\") })",
            "P617",
            2,
        ),
        (
            "import std.ui as ui\ntry ui.run(take \"Hello\", view { Text(\"Hello\") })",
            "P617",
            2,
        ),
        (
            "import std.ui as ui\nfn draw(mut window: ui.Ui) {\nui.draw(window, view { Text(\"Hello\") })\n}",
            "P617",
            3,
        ),
        (
            "import std.ui as ui\nfn draw(mut window: ui.Ui) {\nui.draw(target: mut window, content: view { Text(\"Hello\") })\n}",
            "P617",
            3,
        ),
        (
            "import std.ui as ui\nfn draw(mut windows: List[ui.Ui]) {\nui.draw(mut windows[0], view { Text(\"Hello\") })\n}",
            "P617",
            3,
        ),
        (
            "import std.ui as ui\ntry ui.run(\"Hello\", view { Text(if true { break } else { \"Hello\" }) })",
            "P617",
            2,
        ),
        ("import std.ui as ui\nlet raw = ui.Text", "P618", 2),
        (
            "import std.ui as ui\nlet signal = ui.signal(1)\nlog(signal.version)",
            "P618",
            3,
        ),
        (
            "effect Report { fn note() }\nview App() {\nButton(\"Go\", on_click: fn() { Report.note() })\n}",
            "P619",
            2,
        ),
        (
            "view App(mut names: List[String]) {\nfor name in mut names {\nButton(\"Go\", on_click: fn() { names = []\nlog(name) })\n}\n}",
            "P204",
            4,
        ),
        // A slot must not escape through any ordinary expression or declaration.
        (
            "view App(content: View) {\nlet value = [content]\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet value = {content: \"name\"}\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet value = {\"name\": content}\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet value = content.name\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet value = content[0]\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet value = [0][content]\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet value = content with {}\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet value = \"name\" with { text: content }\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet value = not content\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet value = content()\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet value = len(content)\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet value = if content { \"yes\" } else { \"no\" }\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet value = if true { \"yes\" } else { content }\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet value = match content { _ => \"yes\" }\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet value = match true { _ if content => \"yes\", _ => \"no\" }\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet value = match true { _ => content }\n}",
            "P614",
            2,
        ),
        ("view App(content: View) {\nif content {}\n}", "P614", 2),
        (
            "view App(content: View) {\nif true {} else { let value = content }\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nfor item in content {}\n}",
            "P614",
            2,
        ),
        ("view App(content: View) {\nrepeat content {}\n}", "P614", 2),
        (
            "view App(content: View) {\nscope { let value = content }\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nprototype value = content\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nfn label(value: String = content) {}\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nfn label() { return content }\n}",
            "P615",
            2,
        ),
        (
            "view App(content: View) {\nclass Label { var text: String = content }\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nclass Label { fn text() { let value = content } }\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nprototype String { fn text() { let value = content } }\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet label = fn(value: String = content) {}\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nlet label = fn() { let value = content }\n}",
            "P614",
            2,
        ),
        (
            "view App() {\nvar name = \"\"\nlet label = fn(name: String) {}\n}",
            "P613",
            3,
        ),
        (
            "view App() {\nvar name = \"\"\nfn label(name: String) {}\n}",
            "P613",
            3,
        ),
        (
            "view App() {\nvar name = \"\"\nmatch \"Ana\" { name => {} }\n}",
            "P613",
            3,
        ),
        (
            "view App() {\nvar name = \"\"\nfor name in [\"Ana\"] {}\n}",
            "P613",
            3,
        ),
        (
            "view App() {\nvar name = \"\"\nfor item at name in [\"Ana\"] {}\n}",
            "P613",
            3,
        ),
        (
            "view App() {\nvar name = \"\"\nfor name at i in [\"Ana\"] {}\n}",
            "P613",
            3,
        ),
        (
            "view App(content: View) {\nfor item at i in content {}\n}",
            "P614",
            2,
        ),
        (
            "view App(content: View) {\nfor item in [1] by content {}\n}",
            "P614",
            2,
        ),
    ];
    let mut failures = vec![];
    for (source, code, line) in cases {
        let file = SourceFile::new("views.pr", source);
        let diagnostics = match pear_parser::parse(&file) {
            Ok(program) => {
                check(
                    ModuleUnit {
                        source: file,
                        program,
                    },
                    BTreeMap::new(),
                )
                .diagnostics
            }
            Err(diagnostics) => diagnostics,
        };
        let expected = diagnostics.iter().any(|diagnostic| {
            diagnostic.code == code
                && diagnostic.span.file == "views.pr"
                && diagnostic.span.start.line == line
        });
        let user_facing = diagnostics.iter().all(|diagnostic| {
            let text = diagnostic.render(None);
            diagnostic.span.file == "views.pr"
                && diagnostic.span.start.offset < diagnostic.span.end.offset
                && diagnostic.span.end.offset <= source.len()
                && !text.contains('$')
                && !text.contains("begin_")
        });
        if !expected || !user_facing {
            failures.push(format!(
                "Expected {code} at line {line}:\n{source}\n{:#?}",
                diagnostics
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
