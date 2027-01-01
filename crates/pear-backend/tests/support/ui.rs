use super::*;

const GREETING: &str = r#"
import std.ui as ui
import std.ui.{ Painter, theme }

let profile_title = "Profile"

view Card(save: Action, content: View, title: String = profile_title) {
  Column(gap: 12) {
    Heading(title)
    content()
    Button("Save", on_click: save)
  }
}

view Profile() {
  var name = ""
  var message = "Not saved"
  Card(save: fn() { message = "Hello, " + name }) {
    Input(mut name, label: "Name")
    Status(message)
    Canvas(width: 160, height: 40, label: "Badge: " + message, draw: fn(mut p: Painter) {
      p.rect(0, 0, 160, 40, theme.surface)
      p.text(4, 4, message, theme.accent)
    })
  }
}

fn redraw(mut window: ui.Ui) {
  ui.draw(mut window, view { Profile() })
  for node in ui.tree(window) {
    if node.role == "status" or node.role == "image" { log(node.name) }
  }
}

var window = try ui.open("Profile", headless: true)
redraw(mut window)
log(ui.find(window, "heading", "Profile") != 0)
let name = ui.find(window, "text_input", "Name")
ui.type_text(mut window, name, "Zoë")
redraw(mut window)
let save = ui.find(window, "button", "Save")
ui.click(mut window, save)
redraw(mut window)
log(len(ui.audit(window)))
ui.close(mut window)
"#;

const SHOPPING: &str = r#"
import std.ui as ui
import std.data as data

view Item(label: String) {
  var bought = false
  Checkbox(mut bought, label: label)
  if bought { Status("Bought " + label) }
}

view Shopping(mut items: List[String]) {
  Column() {
    for item at i in mut items by item {
      Row() {
        Item(item)
        Button("Remove", name: "Remove " + item, on_click: fn() {
          data.remove(mut items, i)
        })
      }
    }
  }
}

fn redraw(mut window: ui.Ui, mut items: List[String]) {
  ui.draw(mut window, view { Shopping(mut items) })
  for node in ui.tree(window) {
    if node.role == "checkbox" or node.role == "status" { log(node.name) }
  }
}

var items = ["Milk", "Bread"]
var window = try ui.open("Shopping", headless: true)
redraw(mut window, mut items)
let bread = ui.find(window, "checkbox", "Bread")
ui.click(mut window, bread)
redraw(mut window, mut items)
let remove = ui.find(window, "button", "Remove Milk")
ui.click(mut window, remove)
redraw(mut window, mut items)
log(items)
ui.close(mut window)
"#;

fn run_child(bin: &Path) {
    let executable = bin.join("pear");
    fs::copy(std::env::current_exe().unwrap(), &executable).unwrap();
    let output = Command::new(executable)
        .arg("--exact")
        .arg(std::thread::current().name().unwrap())
        .arg("--nocapture")
        .env("PEAR_UI_TEST_CHILD", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{output:?}"
    );
}

fn build_host(directory: &Directory) {
    // Cargo can put dev-dependency libraries in separate hashed directories.
    // Reuse its intermediate files, but stage both final libraries next to the test.
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).parent().unwrap();
    let build_dir = std::env::var_os("CARGO_BUILD_BUILD_DIR").unwrap_or_else(|| target.into());
    let status = Command::new(env!("CARGO"))
        .args(["build", "--locked", "-p", "pear-ui-host", "--target-dir"])
        .arg(&directory.0)
        .env("CARGO_BUILD_BUILD_DIR", build_dir)
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn headless_actions_and_keyed_state_agree_in_jit_and_native() {
    let directory = Directory::new();
    if std::env::var_os("PEAR_UI_TEST_CHILD").is_none() {
        build_host(&directory);
        return run_child(&directory.0.join("debug"));
    }
    let mut cases = vec![
        (
            GREETING,
            "Not saved\nBadge: Not saved\ntrue\nNot saved\nBadge: Not saved\nHello, Zoë\nBadge: Hello, Zoë\n0\n",
        ),
        (
            SHOPPING,
            "Milk\nBread\nMilk\nBread\nBought Bread\nBread\nBought Bread\n[Bread]\n",
        ),
    ];
    if cfg!(target_os = "macos")
        || (cfg!(target_os = "linux")
            && Command::new("pkg-config")
                .args(["--exists", "gtk+-3.0"])
                .status()
                .is_ok_and(|status| status.success()))
    {
        cases.push((
            r#"
import std.desktop as desktop
import std.gpu as gpu
import std.ui as ui
let event = desktop.Event(1, "Save", 0)
var window = try ui.test(view {
  Column() {
    Button(event.text)
    Button("Save")
    Canvas(width: 32, height: 32, label: event.text, draw: fn(mut p: ui.Painter) {
      p.uniform(1)
      gpu.draw(mut p, gpu.Pipeline("fn shade(uv: vec2f) -> vec4f { return vec4f(uv, 0.0, frame.params.x); }", false),
        [gpu.Vertex(0, 0, 0, 0), gpu.Vertex(1, 0, 1, 0), gpu.Vertex(0, 1, 0, 1)],
        gpu.Texture(1, 1, "ffffffff"))
    })
  }
})
log(ui.find(window, "image", event.text) != 0)
for issue in ui.audit(window) { log(issue.code + ": " + issue.name) }
ui.close(mut window)
"#,
            "true\nduplicate-name: Save\n",
        ));
    }
    for (source, expected) in cases {
        let result = checked(source);
        let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
        assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
        assert_eq!(jit.stdout, expected);
        assert_eq!(native(&result, &directory), jit.stdout);
    }
}

#[test]
fn wasm_rejects_ui_even_for_headless_windows() {
    let errors = pear_backend::compile(&checked(GREETING), &Directory::new().options(Target::Wasm))
        .unwrap_err();
    assert!(
        errors[0]
            .message
            .contains("std.ui requires a native target")
    );
}

#[test]
fn installed_runtime_requires_its_own_ui_libraries() {
    let directory = Directory::new();
    if std::env::var_os("PEAR_UI_TEST_CHILD").is_none() {
        fs::create_dir_all(directory.0.join("bin")).unwrap();
        fs::create_dir_all(directory.0.join("share/pear/runtime/ui")).unwrap();
        return run_child(&directory.0.join("bin"));
    }

    let result = checked(GREETING);
    let run = || pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap_err();
    let compile =
        || pear_backend::compile(&result, &directory.options(Target::Native)).unwrap_err();
    let library = format!("libpear_ui_host.{}", std::env::consts::DLL_EXTENSION);
    assert!(
        run()[0]
            .message
            .contains(&format!("std.ui requires {library}"))
    );
    assert!(
        compile()[0]
            .message
            .contains("std.ui requires libpear_ui_host.a")
    );

    // An incomplete installation must not fall back to a different toolkit.
    let exe = std::env::current_exe().unwrap();
    let runtime = exe.parent().unwrap().join("../share/pear/runtime");
    let host = runtime.join("ui").join(library);
    fs::write(&host, "not a library").unwrap();
    assert!(run()[0].message.contains("cannot read Pear runtime file"));
    install_runtime_sources(&runtime);
    assert!(run()[0].message.contains("cannot load std.ui host"));

    let stub = directory.0.join("outdated.c");
    fs::write(&stub, "unsigned pear_ui_abi(void) { return 0; }").unwrap();
    let clang = pear_backend::discover_toolchain(false).unwrap().clang;
    let status = Command::new(clang)
        .arg("-shared")
        .arg(stub)
        .arg("-o")
        .arg(host)
        .status()
        .unwrap();
    assert!(status.success());
    assert!(run()[0].message.contains("incompatible std.ui host ABI"));
}

fn install_runtime_sources(runtime: &Path) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime");
    for file in fs::read_dir(&source).unwrap() {
        let file = file.unwrap();
        if file.path().is_file() {
            std::os::unix::fs::symlink(file.path(), runtime.join(file.file_name())).unwrap();
        }
    }
    for path in ["ui/pear_ui.h", "ui/bindings.c"] {
        std::os::unix::fs::symlink(source.join(path), runtime.join(path)).unwrap();
    }
}

#[test]
fn installed_runtime_rejects_mispackaged_ui_and_scheduler_libraries() {
    let directory = Directory::new();
    let ext = std::env::consts::DLL_EXTENSION;
    if std::env::var_os("PEAR_UI_TEST_CHILD").is_none() {
        let runtime = directory.0.join("share/pear/runtime");
        fs::create_dir_all(directory.0.join("bin")).unwrap();
        fs::create_dir_all(runtime.join("ui")).unwrap();
        fs::create_dir_all(runtime.join("scheduler")).unwrap();
        install_runtime_sources(&runtime);
        // A loadable library is not necessarily the UI host.
        let llvm = pear_backend::discover_toolchain(false)
            .unwrap()
            .llvm_library;
        std::os::unix::fs::symlink(
            llvm.canonicalize().unwrap(),
            runtime.join(format!("ui/libpear_ui_host.{ext}")),
        )
        .unwrap();
        fs::write(
            runtime.join(format!("scheduler/libpear_scheduler.{ext}")),
            "not a shared library",
        )
        .unwrap();
        return run_child(&directory.0.join("bin"));
    }

    let jit = directory.options(Target::Jit);
    let errors = pear_backend::run(&checked(GREETING), &[], &jit).unwrap_err();
    assert!(errors[0].message.contains("does not export pear_ui_abi"));
    let tasks = checked("fn answer() -> Nat { 42 }\nlet task = async answer()\nlog(await task)");
    let errors = pear_backend::run(&tasks, &[], &jit).unwrap_err();
    assert_eq!(errors[0].code, "P500");
    assert!(
        errors[0].message.contains("libpear_scheduler"),
        "{errors:?}"
    );
    let errors = pear_backend::compile(&tasks, &directory.options(Target::Native)).unwrap_err();
    assert!(
        errors[0]
            .message
            .contains("async requires libpear_scheduler.a")
    );
}
