mod support;

use pear_core::contracts::CheckOptions;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::{
    fs,
    io::{self, Write},
    path::Path,
    process::Command,
};
use support::{Fixture, cli, json, root};

fn invoke(arguments: &[&str]) -> (i32, String, String) {
    let mut stdout = vec![];
    let mut stderr = vec![];
    let arguments = arguments
        .iter()
        .map(|arg| (*arg).into())
        .collect::<Vec<_>>();
    let code = pear_cli::run_with_io(&arguments, &mut stdout, &mut stderr);
    (
        code,
        String::from_utf8(stdout).unwrap(),
        String::from_utf8(stderr).unwrap(),
    )
}

#[test]
fn help_and_version_have_no_compilation_side_effects() {
    for arguments in [
        vec![],
        vec!["--help"],
        vec!["-h"],
        vec!["help"],
        vec!["check", "--help"],
    ] {
        let (code, stdout, stderr) = invoke(&arguments);
        assert_eq!(code, 0);
        assert!(stdout.contains("Usage: pear"));
        assert!(stderr.is_empty());
    }
    for arguments in [vec!["--version"], vec!["-V"]] {
        let (code, stdout, stderr) = invoke(&arguments);
        assert_eq!(code, 0);
        assert!(stdout.starts_with("pear "));
        assert!(stderr.is_empty());
    }
    assert_eq!(pear_cli::run_cli(&["--version".into()]), 0);
}

#[test]
fn copied_cli_loads_packaged_standard_sources_outside_the_checkout_cwd() {
    let fixture = Fixture::new();
    let binary = fixture.0.join("installed-pear");
    fs::copy(env!("CARGO_BIN_EXE_pear"), &binary).unwrap();
    fixture.write(
        "main.pr",
        r#"
    import std.maths as maths
    import std.data as data
    log(try maths.sqrt(9.0))
    log("green pear".replace("green", "ripe"))
    log(try data.text("pear".bytes()))
    "#,
    );
    let output = Command::new(&binary)
        .args(["run", "main.pr", "--json", "--cache-dir", "cache"])
        .current_dir(&fixture.0)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let report = json(&output);
    assert_eq!(report["stdout"], "3\nripe pear\npear\n");
    let compiled = report["execution"]["compiled_functions"]
        .as_array()
        .unwrap();
    for name in [
        "std.maths.sqrt",
        "std.data.text",
        "String.replace",
        "String.bytes",
    ] {
        assert!(compiled.iter().any(|value| value == name), "{name}");
    }
    if let Some(directory) = std::env::var_os("GROUNDWORK_EVIDENCE_DIR") {
        fs::write(
            Path::new(&directory).join("packaged-stdlib.json"),
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
    }
}

#[test]
fn invalid_arguments_are_usage_errors_in_text_and_json() {
    for (arguments, expected) in [
        (vec!["unknown"], "Unknown command"),
        (vec!["check", "--unknown"], "Unknown option"),
        (vec!["check", "--proof-limit"], "Missing value"),
        (vec!["check", "--cache-dir"], "Missing value"),
        (vec!["check", "--search-path"], "Missing value"),
        (vec!["compile", "--target"], "Missing value"),
        (vec!["compile", "--output"], "Missing value"),
        (vec!["run", "--record"], "Missing value"),
        (vec!["check", "--record", "recording.json"], "requires run"),
        (vec!["compile", "--optimize"], "Missing value"),
        (vec!["check", "--proof-limit", "bad"], "Invalid number"),
        (vec!["check", "--proof-limit", "0"], "positive"),
        (vec!["compile", "--optimize", "4"], "zero through three"),
        (vec!["compile", "--optimize", "999"], "Invalid number"),
        (vec!["compile", "--target", "other"], "Unknown target"),
        (vec!["check", "--target", "wasm"], "requires compile"),
        (vec!["run", "--output", "out"], "requires compile"),
        (vec!["check", "--optimize", "1"], "requires run or compile"),
        (vec!["check", "--debug"], "requires run or compile"),
        (vec!["check", "--check"], "requires fmt"),
        (vec!["check", "--stdout"], "requires fmt"),
        (vec!["fmt", "--check", "--stdout"], "cannot be combined"),
        (vec!["run", "one.pr", "two.pr"], "exactly one"),
    ] {
        let (code, _, stderr) = invoke(&arguments);
        assert_eq!(code, 2, "{arguments:?}: {stderr}");
        assert!(stderr.contains(expected), "{arguments:?}: {stderr}");
        let mut arguments = arguments;
        arguments.push("--json");
        let (code, stdout, stderr) = invoke(&arguments);
        assert_eq!(code, 2);
        assert!(stderr.is_empty());
        let result: serde_json::Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(result["exit_code"], 2);
        assert!(
            result["error"].as_str().unwrap().contains(expected),
            "{arguments:?}: {result}"
        );
    }
}

#[test]
fn check_pipeline_reports_io_syntax_module_and_type_errors() {
    let fixture = Fixture::new();
    let missing = fixture.0.join("missing.pr");
    let invalid_utf8 = fixture.0.join("invalid-utf8.pr");
    fs::write(&invalid_utf8, [0xff, 0xfe]).unwrap();
    let syntax = fixture.write("syntax.pr", "fn {\n");
    let module = fixture.write("module.pr", "import missing.module as missing\n");
    let types = fixture.write("types.pr", "let value: Int = \"text\"\n");
    for (path, expected_code) in [
        (&missing, 3),
        (&invalid_utf8, 3),
        (&syntax, 1),
        (&module, 1),
        (&types, 1),
    ] {
        let output = cli(&["check", path.to_str().unwrap(), "--json", "--no-cache"]);
        let result = json(&output);
        assert_eq!(output.status.code(), Some(expected_code), "{result}");
        assert!(
            !result["diagnostics"].as_array().unwrap().is_empty(),
            "{result}"
        );
        assert!(result["proofs"].as_array().unwrap().is_empty());
    }
    let errors = pear_cli::check_file(
        Path::new("unused.pr"),
        &CheckOptions {
            proof_limit: 0,
            ..CheckOptions::default()
        },
    )
    .unwrap_err();
    assert!(errors[0].message.contains("positive"));
}

#[test]
fn default_and_directory_source_selection_are_deterministic() {
    let fixture = Fixture::new();
    let command = |arguments: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_pear"))
            .args(arguments)
            .current_dir(&fixture.0)
            .output()
            .unwrap()
    };
    let empty = command(&["check", "--json"]);
    assert_eq!(empty.status.code(), Some(2));
    assert!(json(&empty)["error"].as_str().unwrap().contains("No .pr"));
    let first = fixture.write("z.pr", "log(7)\n");
    fixture.write("ignored.txt", "not pear");
    fs::create_dir(fixture.0.join("folder.pr")).unwrap();
    let one = command(&["check", "--json", "--no-cache"]);
    assert!(one.status.success(), "{}", json(&one));
    assert_eq!(json(&one)["files"].as_array().unwrap().len(), 1);
    let one_run = command(&["run", "--json", "--no-cache"]);
    assert!(one_run.status.success(), "{}", json(&one_run));
    assert_eq!(json(&one_run)["stdout"], "7\n");
    fixture.write("a.pr", "log(8)\n");
    let many = command(&["check", ".", "z.pr", "--json", "--no-cache"]);
    assert!(many.status.success(), "{}", json(&many));
    let files = json(&many)["files"].as_array().unwrap().clone();
    assert_eq!(files.len(), 2);
    assert!(files[0]["file"].as_str().unwrap().ends_with("a.pr"));
    assert_eq!(command(&["run", "--json"]).status.code(), Some(2));
    fixture.write("main.pr", "log(9)\n");
    let main = command(&["run", "--json", "--no-cache"]);
    assert!(main.status.success(), "{}", json(&main));
    assert_eq!(json(&main)["stdout"], "9\n");
    let explicit = command(&[
        "check",
        "--no-cache",
        "--json",
        "--",
        first.to_str().unwrap(),
    ]);
    assert!(explicit.status.success(), "{}", json(&explicit));
}

#[test]
fn pear_test_reports_each_case_and_keeps_an_earlier_failure() {
    let pass = cli(&["test", "examples/testing", "--no-cache"]);
    assert!(pass.status.success(), "{pass:?}");
    let text = String::from_utf8(pass.stdout).unwrap();
    assert!(text.contains("A score of 80 passes"), "{text}");
    assert!(text.contains("below_threshold"), "{text}");
    assert!(text.contains("2 passed; 0 failed"), "{text}");

    let both = cli(&[
        "test",
        "examples/testing/pass.pr",
        "examples/testing",
        "examples/failing-tests/threshold.pr",
        "--json",
        "--no-cache",
    ]);
    let report = json(&both);
    assert_eq!(both.status.code(), Some(4), "{report}");
    assert_eq!(report["tests"]["passed"], 2);
    assert_eq!(report["tests"]["failed"], 1);
    let results = report["tests"]["results"].as_array().unwrap();
    assert_eq!(results.len(), 3);
    assert_eq!(results[0]["name"], "wrong_threshold");
    assert_eq!(results[0]["ok"], false);
    let error = results[0]["stderr"].as_str().unwrap();
    assert!(error.contains("AssertionError"), "{error}");
    assert!(error.contains("The minimum score is 80"), "{error}");
    assert_eq!(results[1]["description"], "A score of 80 passes");
    assert_eq!(results[2]["name"], "below_threshold");
    assert_eq!(results[2]["ok"], true);
}

#[test]
fn pear_test_runs_only_annotated_functions_and_propagates_inferred_errors() {
    let fixture = Fixture::new();
    fixture.write(
        "other.pr",
        "annotation test on function\n@test fn metadata() { log(\"local annotation\") }\n",
    );
    let path = fixture.write(
        "suite.pr",
        r#"
module suite
import std.testing.{assert, AssertionError, test}

class Problem { construct(message: String) {} }
fn reject() fails Problem { return Err(Problem("rejected")) }

@test fn forwards() { try reject() }
@test fn assertion() fails AssertionError { let result = assert(false); result }
@test fn plain() { log("ran") }

log("ordinary script")
"#,
    );
    let script = cli(&["run", path.to_str().unwrap(), "--no-cache"]);
    assert!(script.status.success(), "{script:?}");
    assert_eq!(script.stdout, b"ordinary script\n");

    let output = Command::new(env!("CARGO_BIN_EXE_pear"))
        .args(["test", "--json"])
        .current_dir(&fixture.0)
        .output()
        .unwrap();
    let report = json(&output);
    assert_eq!(output.status.code(), Some(4), "{report}");
    assert_eq!(report["stdout"], "ran\n");
    assert_eq!(report["tests"]["passed"], 1);
    assert_eq!(report["tests"]["failed"], 2);
    let results = &report["tests"]["results"];
    assert!(results[0]["stderr"].as_str().unwrap().contains("rejected"));
    assert!(
        results[1]["stderr"]
            .as_str()
            .unwrap()
            .contains("assertion failed")
    );
    assert_eq!(results[2]["stdout"], "ran\n");

    fixture.write(
        "suite.pr",
        "import std.testing.{assert, test}\n@test fn ignored() { let r = assert(false); log(r) }\n",
    );
    let output = cli(&["test", path.to_str().unwrap(), "--json"]);
    let report = json(&output);
    assert_eq!(output.status.code(), Some(1), "{report}");
    assert_eq!(report["diagnostics"][0]["code"], "P302");
    assert_eq!(report["tests"]["total"], 0);
}

#[test]
fn pear_test_requires_real_tests_and_proved_models() {
    let fixture = Fixture::new();
    let directory = fixture.0.to_str().unwrap();
    let empty = cli(&["test", directory]);
    assert_eq!(empty.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&empty.stderr).contains("No tests found"));

    fixture.write("none.pr", "log(\"@test\")\n// @test fn fake() {}\n");
    let none = cli(&["test", directory, "--json"]);
    assert_eq!(none.status.code(), Some(1));
    assert_eq!(json(&none)["tests"]["total"], 0);

    for source in [
        "@test fn missing_import() {}\n",
        "import std.testing.{test}\n@test(\"\") fn empty_description() {}\n",
        "import std.testing.{test}\n@test fn invalid(n: Nat) { log(n) }\n",
    ] {
        let invalid = fixture.write("suite.pr", source);
        let output = cli(&["test", invalid.to_str().unwrap(), "--json"]);
        let report = json(&output);
        assert_eq!(output.status.code(), Some(1), "{source}: {report}");
        assert_eq!(
            report["diagnostics"][0]["code"], "P070",
            "{source}: {report}"
        );
    }

    let model = fs::read_to_string(root().join("examples/error_model_threshold.pr")).unwrap();
    fixture.write(
        "suite.pr",
        &format!("import std.testing.{{test}}\n{model}\n@test fn blocked() {{ log(1) }}\n"),
    );
    let blocked = cli(&["test", directory, "--json", "--no-cache"]);
    let report = json(&blocked);
    assert_eq!(blocked.status.code(), Some(1), "{report}");
    assert_eq!(report["proofs"][0]["status"], "violation");
    assert_eq!(report["tests"]["total"], 0);
    assert_eq!(report["stdout"], "");
}

#[test]
fn pear_test_checks_the_test_call_for_required_providers() {
    let fixture = Fixture::new();
    let suite = fixture.write(
        "effect.pr",
        "import std.testing as t\neffect Sensor { fn read() -> Int }\n@t.test fn measure() { log(Sensor.read()) }\nlet measure = fn() {}\n",
    );
    let output = cli(&["test", suite.to_str().unwrap(), "--json", "--no-cache"]);
    let report = json(&output);
    assert_eq!(output.status.code(), Some(1), "{report}");
    assert_eq!(report["diagnostics"][0]["code"], "P301");
    assert_eq!(report["diagnostics"][0]["range"][0], 3);
}

#[test]
fn formatting_writes_checks_and_reports_parse_errors() {
    let fixture = Fixture::new();
    let path = fixture.write(
        "format.pr",
        "fn value() -> Int {\nreturn 7\n}\nlog(value())\n",
    );
    let path = path.to_str().unwrap();
    let check = cli(&["fmt", path, "--check", "--json"]);
    assert_eq!(check.status.code(), Some(1));
    assert_eq!(json(&check)["files"][0]["changed"], true);
    let preview = cli(&["fmt", path, "--stdout", "--json"]);
    assert!(preview.status.success());
    let formatted = json(&preview)["stdout"].as_str().unwrap().to_owned();
    assert!(formatted.contains("\n  return 7\n"));
    let write = cli(&["fmt", path, "--json"]);
    assert!(write.status.success());
    assert_eq!(fs::read_to_string(path).unwrap(), formatted);
    let check = cli(&["fmt", path, "--check", "--json"]);
    assert!(check.status.success());
    assert_eq!(json(&check)["files"][0]["changed"], false);
    assert!(cli(&["fmt", path]).status.success());
    let syntax = fixture.write("syntax.pr", "fn {\n");
    assert_eq!(
        cli(&["fmt", syntax.to_str().unwrap(), "--json"])
            .status
            .code(),
        Some(1)
    );
    let missing = fixture.0.join("missing.pr");
    assert_eq!(
        cli(&["fmt", missing.to_str().unwrap(), "--json"])
            .status
            .code(),
        Some(3)
    );
}

#[cfg(unix)]
#[test]
fn fmt_previews_read_only_files_and_reports_permission_errors() {
    let fixture = Fixture::new();
    let original = "fn value() -> Int {\nreturn 7\n}\n";
    let path = fixture.write("value.pr", original);
    let source = path.to_str().unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&fixture.0, fs::Permissions::from_mode(0o111)).unwrap();
    // A privileged account may still be able to list the directory or edit the file.
    let can_list = fs::read_dir(&fixture.0).is_ok();
    let (status, _, error) = invoke(&["fmt", fixture.0.to_str().unwrap(), "--check"]);
    let (code, preview, _) = invoke(&["fmt", source, "--stdout"]);
    fs::set_permissions(&fixture.0, fs::Permissions::from_mode(0o700)).unwrap();
    if can_list {
        assert_eq!(status, 1);
    } else {
        assert_eq!(status, 2);
        assert!(error.contains("Cannot list"), "{error}");
    }

    assert_eq!(code, 0);
    assert!(preview.contains("\n  return 7\n"));
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    let writable = fs::OpenOptions::new().write(true).open(&path).is_ok();
    let (code, _, error) = invoke(&["fmt", source]);
    if writable {
        assert_eq!(code, 0);
        assert_eq!(fs::read_to_string(path).unwrap(), preview);
    } else {
        assert_eq!(code, 3);
        assert!(error.contains("Cannot write source"), "{error}");
        assert_eq!(fs::read_to_string(path).unwrap(), original);
    }
}

#[test]
fn proof_messages_include_status_trace_and_vacuity() {
    for (source, expected) in [
        ("examples/model_guarded.pr", "proved"),
        ("examples/model_unreachable.pr", "0 Completed (unreachable)"),
        ("examples/error_model_unguarded.pr", " → "),
        ("examples/error_model_unbounded.pr", "incomplete"),
    ] {
        let output = cli(&["check", source, "--no-cache"]);
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{source}: {output:?}"
        );
    }
}

#[test]
fn module_search_paths_lint_and_cache_failures_are_exposed() {
    let fixture = Fixture::new();
    let modules = fixture.0.join("modules");
    fs::create_dir(&modules).unwrap();
    fs::write(
        modules.join("numbers.pr"),
        "module numbers\nexport fn number() -> Int { 7 }\n",
    )
    .unwrap();
    let path = fixture.write(
        "main.pr",
        "import numbers as numbers\nlog(numbers.number())\n",
    );
    let check = cli(&[
        "check",
        path.to_str().unwrap(),
        "-I",
        modules.to_str().unwrap(),
        "--json",
        "--no-cache",
    ]);
    assert!(check.status.success(), "{}", json(&check));
    let lint = cli(&[
        "lint",
        "examples/modules/lint_unused.pr",
        "--json",
        "--no-cache",
    ]);
    assert!(lint.status.success(), "{}", json(&lint));
    assert!(
        json(&lint)["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| diagnostic["severity"] == "warning")
    );
    let not_directory = fixture.write("cache-file", "");
    let check = cli(&[
        "check",
        "examples/model_guarded.pr",
        "--json",
        "--cache-dir",
        not_directory.to_str().unwrap(),
    ]);
    assert_eq!(check.status.code(), Some(3), "{}", json(&check));
}

#[test]
fn backend_output_paths_options_arguments_and_failures() {
    let fixture = Fixture::new();
    let source = fixture.write("main.pr", "log(7)\n");
    let binary = fixture.0.join("native");
    let compiled = cli(&[
        "compile",
        source.to_str().unwrap(),
        "-o",
        binary.to_str().unwrap(),
        "-O",
        "1",
        "--debug",
        "--json",
        "--no-cache",
    ]);
    assert!(compiled.status.success(), "{}", json(&compiled));
    let artifact = &json(&compiled)["artifact"];
    assert_eq!(artifact["format_version"], 2);
    assert_eq!(artifact["target"], "native");
    assert_eq!(artifact["path"], binary.to_str().unwrap());
    let ir = fs::read_to_string(artifact["llvm_ir"].as_str().unwrap()).unwrap();
    assert!(ir.contains("!DILocation") && ir.contains("main.pr"));
    let output = Command::new(&binary).output().unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"7\n");
    let run = cli(&[
        "run",
        source.to_str().unwrap(),
        "-O",
        "0",
        "--debug",
        "--json",
        "--no-cache",
    ]);
    assert!(run.status.success(), "{}", json(&run));
    assert_eq!(json(&run)["stdout"], "7\n");
    let args_source = fixture.write("args.pr", "import std.cli as cli\nlog(cli.args())\n");
    let arguments = cli(&[
        "run",
        args_source.to_str().unwrap(),
        "--no-cache",
        "--",
        "--json",
        "--help",
        "--",
        "a b",
    ]);
    assert!(arguments.status.success(), "{arguments:?}");
    assert_eq!(arguments.stdout, b"[--json, --help, --, a b]\n");
    let output = cli(&[
        "compile",
        source.to_str().unwrap(),
        "--output",
        fixture.0.to_str().unwrap(),
        "--json",
        "--no-cache",
    ]);
    assert_eq!(output.status.code(), Some(3), "{}", json(&output));
    let same_source = cli(&[
        "compile",
        source.to_str().unwrap(),
        "--output",
        source.to_str().unwrap(),
        "--json",
        "--no-cache",
    ]);
    assert_eq!(same_source.status.code(), Some(3), "{}", json(&same_source));
    assert_eq!(fs::read_to_string(&source).unwrap(), "log(7)\n");
    let failed_tool = Command::new(env!("CARGO_BIN_EXE_pear"))
        .args(["run", source.to_str().unwrap(), "--json", "--no-cache"])
        .env("PEAR_CLANG", fixture.0.join("absent-clang"))
        .current_dir(root())
        .output()
        .unwrap();
    assert_eq!(failed_tool.status.code(), Some(3), "{}", json(&failed_tool));
}

#[test]
fn stdin_flows_before_eof_and_status_survives_all_targets() {
    use std::{io::Read, process::Stdio, sync::mpsc, time::Duration};
    let fixture = Fixture::new();
    let source = fixture.write(
        "filter.pr",
        r#"
import std.cli as cli
import std.terminal as term
log(try cli.read_stdin(4))
while true {
  let line = try cli.read_line()
  if line.is_empty() { break }
  try term.write(">" + line)
}
try cli.set_exit_code(42)
"#,
    );
    let mut jit = Command::new(env!("CARGO_BIN_EXE_pear"));
    jit.arg("run").arg(&source);
    let native = fixture.0.join("filter");
    let wasm = fixture.0.join("filter.wasm");
    for (target, output) in [("native", &native), ("wasm", &wasm)] {
        let built = cli(&[
            "compile",
            source.to_str().unwrap(),
            "--target",
            target,
            "-o",
            output.to_str().unwrap(),
        ]);
        assert!(built.status.success(), "{built:?}");
    }
    let mut host =
        Command::new(std::env::var_os("PEAR_WASM_HOST").unwrap_or_else(|| "wasmtime".into()));
    host.arg(wasm);
    for mut program in [jit, Command::new(native), host] {
        let mut child = program
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(b"\0\xff!").unwrap();
        let mut output = child.stdout.take().unwrap();
        let (send, recv) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut first = [0; 7];
            output.read_exact(&mut first).unwrap();
            send.send(first).unwrap();
            let mut rest = String::new();
            output.read_to_string(&mut rest).unwrap();
            rest
        });
        let first = recv.recv_timeout(Duration::from_secs(30));
        if first.is_ok() {
            input.write_all("\n🍐\r\nlast".as_bytes()).unwrap();
        }
        drop(input);
        let status = child.wait().unwrap();
        assert_eq!(first.expect("output before closing stdin"), *b"00ff21\n");
        assert_eq!(reader.join().unwrap(), ">\n>🍐\r\n>last");
        assert_eq!(status.code(), Some(42));
    }
}

#[test]
fn intentional_status_is_distinct_from_unhandled_errors() {
    let fixture = Fixture::new();
    let source = fixture.write(
        "status.pr",
        r#"
import std.cli as cli
try cli.set_exit_code(1)
log("finished")
if len(cli.args()) > 0 { try cli.set_exit_code(256) }
"#,
    );
    let path = source.to_str().unwrap();
    let output = cli(&["run", path, "--json"]);
    let report = json(&output);
    assert_eq!(output.status.code(), Some(1), "{report}");
    assert_eq!(report["execution"]["runtime_failed"], false);
    assert_eq!(report["stdout"], "finished\n");
    assert_eq!(report["stderr"], "");
    let failed = cli(&["run", path, "--json", "--", "invalid"]);
    let report = json(&failed);
    assert_eq!(failed.status.code(), Some(4), "{report}");
    assert_eq!(report["execution"]["runtime_failed"], true);
    assert!(report["stderr"].as_str().unwrap().contains("CliError"));
}

#[test]
fn native_adapter_is_host_selected_and_preserves_binary_data() {
    let fixture = Fixture::new();
    let adapter = fixture.0.join("adapter.so");
    let status = Command::new("cc")
        .args(["-shared", "-fPIC", "runtime/tests/native_adapter.c", "-o"])
        .arg(&adapter)
        .current_dir(root())
        .status()
        .unwrap();
    assert!(status.success());
    let source = fixture.write(
        "adapter.pr",
        r#"
import std.native as native
import std.cli as cli
let input = try cli.read_stdin()
let result = native.call("TEST", "after_colon", input)
log(try result)
log(try result)
"#,
    );
    let binary = fixture.0.join("adapter");
    let built = cli(&[
        "compile",
        source.to_str().unwrap(),
        "-o",
        binary.to_str().unwrap(),
    ]);
    assert!(built.status.success(), "{built:?}");
    let denied = Command::new(&binary)
        .env_remove("PEAR_NATIVE_TEST")
        .output()
        .unwrap();
    assert_eq!(denied.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&denied.stderr).contains("NativeError"));
    let mut jit = Command::new(env!("CARGO_BIN_EXE_pear"));
    jit.arg("run").arg(source);
    for mut program in [jit, Command::new(binary)] {
        let mut child = program
            .env("PEAR_NATIVE_TEST", &adapter)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"key:\0\xff")
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, b"00ff\n00ff\n");
    }
}

#[test]
fn cli_example_writes_the_sum_or_fails_without_a_partial_result() {
    let sum = cli(&["run", "examples/cli.pr", "--", "20", "-3", "25"]);
    assert!(sum.status.success(), "{sum:?}");
    assert_eq!(sum.stdout, b"42\n");
    assert!(sum.stderr.is_empty());
    let invalid = cli(&["run", "examples/cli.pr", "--", "20", "oops"]);
    assert_eq!(invalid.status.code(), Some(4));
    assert!(invalid.stdout.is_empty());
    assert!(
        String::from_utf8(invalid.stderr)
            .unwrap()
            .contains("decimal")
    );
}

#[test]
fn check_does_not_discover_or_invoke_backend_tools() {
    let result = Command::new(env!("CARGO_BIN_EXE_pear"))
        .args(["check", "examples/hello.pr", "--json", "--no-cache"])
        .env("PEAR_CLANG", "unavailable-tool")
        .env("PEAR_LLVM_LIBRARY", "unavailable-library")
        .current_dir(root())
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", json(&result));
    assert!(json(&result)["artifact"].is_null());
    assert!(json(&result)["execution"].is_null());
}

#[cfg(unix)]
#[test]
fn non_utf8_arguments_return_usage_error() {
    use std::os::unix::ffi::OsStringExt;
    let result = Command::new(env!("CARGO_BIN_EXE_pear"))
        .args(["run", "examples/cli.pr", "--"])
        .arg(std::ffi::OsString::from_vec(vec![0xff]))
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&result.stderr).contains("UTF-8"));
}

// APFS rejects invalid UTF-8 before the CLI can enumerate the directory.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn non_utf8_source_filenames_return_usage_error() {
    use std::os::unix::ffi::OsStringExt;
    let fixture = Fixture::new();
    let invalid_name = std::ffi::OsString::from_vec(vec![0xff, b'.', b'p', b'r']);
    fs::write(fixture.0.join(invalid_name), "log(7)\n").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_pear"))
        .args(["check", "--json", "--no-cache"])
        .current_dir(&fixture.0)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(2));
    assert!(json(&result)["error"].as_str().unwrap().contains("UTF-8"));
}

struct BrokenOutput;
impl Write for BrokenOutput {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::new(io::ErrorKind::BrokenPipe, "closed output"))
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn closed_output_streams_return_tool_failure() {
    for arguments in [
        vec!["--help"],
        vec!["lsp", "--help"],
        vec!["--version"],
        vec!["unknown"],
        vec!["unknown", "--json"],
        vec!["check", "examples/hello.pr", "--json", "--no-cache"],
        vec!["check", "examples/error_score_literal.pr", "--no-cache"],
    ] {
        let arguments = arguments
            .iter()
            .map(|arg| (*arg).into())
            .collect::<Vec<_>>();
        assert_eq!(
            pear_cli::run_with_io(&arguments, &mut BrokenOutput, &mut BrokenOutput),
            3
        );
    }
}

fn benchmark_executable() -> std::path::PathBuf {
    Path::new(env!("CARGO_BIN_EXE_pear"))
        .parent()
        .unwrap()
        .join("examples/pear-bench")
}

fn benchmark(arguments: &[&str], directory: &Path, pear: &Path) -> std::process::Output {
    Command::new(benchmark_executable())
        .args(arguments)
        .env("PEAR_BIN", pear)
        .current_dir(directory)
        .output()
        .expect("Build the pear-bench example before the CLI tests.")
}

#[test]
fn benchmark_tool_measures_real_execution_and_preserves_failed_observations() {
    let fixture = Fixture::new();
    let evidence = fixture.0.join("measurements");
    let pear = Path::new(env!("CARGO_BIN_EXE_pear"));
    for sample_count in ["3", "4"] {
        let result = benchmark(
            &[
                "--samples",
                sample_count,
                "--output",
                evidence.to_str().unwrap(),
            ],
            &root(),
            pear,
        );
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let measurements: serde_json::Value =
            serde_json::from_slice(&fs::read(evidence.join("measurements.json")).unwrap()).unwrap();
        let samples = measurements["samples"].as_array().unwrap();
        assert_eq!(samples.len(), sample_count.parse::<usize>().unwrap());
        let mut execution = vec![];
        for sample in samples {
            assert_eq!(sample["stdout"], "550000\n");
            let seconds = sample["generated_execution_seconds"].as_f64().unwrap();
            assert!(seconds > 0.0);
            execution.push(seconds * 1000.0);
            assert!(sample["orc_startup_seconds"].as_f64().unwrap() > 0.0);
            assert_eq!(sample["one_line_edit"]["proofs"][0]["status"], "violation");
            let native = sample["native_compilation"].as_array().unwrap();
            assert_eq!(native.len(), 2);
            for (workload, name, before, after) in [
                (&native[0], "hello", "Hello\n", "Hallo\n"),
                (&native[1], "functions", "496\n", "497\n"),
            ] {
                assert_eq!(workload["workload"], name);
                let phases = workload["phases"].as_array().unwrap();
                assert_eq!(phases.len(), 3);
                for (phase, label, expected) in [
                    (&phases[0], "cold", before),
                    (&phases[1], "unchanged", before),
                    (&phases[2], "edit", after),
                ] {
                    assert_eq!(phase["phase"], label);
                    assert_eq!(phase["stdout"], expected);
                    assert_eq!(phase["exit_code"], 0);
                    assert!(phase["seconds"].as_f64().unwrap() > 0.0);
                    assert!(phase["executable_bytes"].as_u64().unwrap() > 0);
                }
            }
        }
        execution.sort_by(f64::total_cmp);
        let expected_median = if samples.len() == 3 {
            execution[1]
        } else {
            (execution[1] + execution[2]) / 2.0
        };
        let result: serde_json::Value =
            serde_json::from_slice(&fs::read(evidence.join("benchmark-result.json")).unwrap())
                .unwrap();
        assert_eq!(result["observations"][0]["status"], "passed");
        let measurements = result["measurements"].as_array().unwrap();
        assert_eq!(measurements.len(), 12);
        let median = measurements
            .iter()
            .find(|value| value["name"] == "generated-execution")
            .unwrap();
        let actual_median = median["value"].as_f64().unwrap();
        // JSON round trips and unit conversion can change the last few bits.
        let rounding_tolerance = 8.0 * f64::EPSILON * expected_median.abs().max(1.0);
        assert!(
            (actual_median - expected_median).abs() <= rounding_tolerance,
            "median {actual_median} differs from {expected_median}"
        );
    }

    for samples in ["0", "not-a-number"] {
        let result = benchmark(
            &["--samples", samples, "--output", evidence.to_str().unwrap()],
            &root(),
            pear,
        );
        assert_eq!(result.status.code(), Some(1));
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(evidence.join("benchmark-result.json")).unwrap())
                .unwrap();
        assert_eq!(saved["observations"][0]["status"], "failed");
    }
    for arguments in [
        vec!["--output", evidence.to_str().unwrap(), "--samples"],
        vec!["--output", evidence.to_str().unwrap(), "--unknown", "3"],
    ] {
        let result = benchmark(&arguments, &root(), pear);
        assert_eq!(result.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&result.stderr).contains("benchmark"));
    }
    let result = benchmark(
        &["--samples", "3", "--output", evidence.to_str().unwrap()],
        &root(),
        &fixture.0.join("missing-pear"),
    );
    assert_eq!(result.status.code(), Some(1));
    let failure: serde_json::Value =
        serde_json::from_slice(&fs::read(evidence.join("benchmark-failure.json")).unwrap())
            .unwrap();
    assert!(!failure["error"].as_str().unwrap().is_empty());
}

#[test]
fn benchmark_tool_rejects_wrong_workloads_and_incremental_results() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.0.join("benchmarks")).unwrap();
    fs::create_dir(fixture.0.join("examples")).unwrap();
    let workload = fixture.0.join("benchmarks/workload.pr");
    let model = fixture.0.join("examples/model_guarded.pr");
    let evidence = fixture.0.join("evidence");
    let original = fs::read_to_string(root().join("examples/model_guarded.pr")).unwrap();
    fs::write(&model, &original).unwrap();
    let pear = Path::new(env!("CARGO_BIN_EXE_pear"));
    let arguments = ["--samples", "3", "--output", evidence.to_str().unwrap()];

    fs::write(&workload, "let value: Int = \"wrong\"\n").unwrap();
    let result = benchmark(&arguments, &fixture.0, pear);
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("did not check"));

    fs::write(&workload, "fn {\n").unwrap();
    let result = benchmark(&arguments, &fixture.0, pear);
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("P0"));

    fs::write(&workload, "log(1)\n").unwrap();
    let result = benchmark(&arguments, &fixture.0, pear);
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("workload failed"));
    let actual: serde_json::Value =
        serde_json::from_slice(&fs::read(evidence.join("measurements.json")).unwrap()).unwrap();
    assert_eq!(actual["samples"][0]["stdout"], "1\n");

    fs::write(
        &workload,
        fs::read_to_string(root().join("benchmarks/workload.pr")).unwrap(),
    )
    .unwrap();
    let result = benchmark(&arguments, &fixture.0, Path::new("/usr/bin/false"));
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("startup workload failed"));
    fs::write(&model, "fn {\n").unwrap();
    let result = benchmark(&arguments, &fixture.0, pear);
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("P0"));
    fs::write(&model, original.replacen("s >= 80", "s >= 81", 1)).unwrap();
    let result = benchmark(&arguments, &fixture.0, pear);
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("Incremental correctness failed"));

    fs::remove_file(&workload).unwrap();
    let result = benchmark(&arguments, &fixture.0, pear);
    assert_eq!(result.status.code(), Some(1));

    for output_from_environment in [true, false] {
        let mut command = Command::new(benchmark_executable());
        command
            .args(["--samples", "3"])
            .env_remove("PEAR_BIN")
            .current_dir(&fixture.0);
        let expected_directory = if output_from_environment {
            command.env("GROUNDWORK_EVIDENCE_DIR", &evidence);
            evidence.clone()
        } else {
            command.env_remove("GROUNDWORK_EVIDENCE_DIR");
            fixture.0.join(".groundwork/tmp/benchmarks")
        };
        let result = command.output().unwrap();
        assert_eq!(result.status.code(), Some(1));
        assert!(expected_directory.join("benchmark-failure.json").is_file());
    }
}

fn lsp_fixture() -> Fixture {
    let fixture = Fixture::new();
    // Only executables created by this test may be found on PATH.
    fs::create_dir(fixture.0.join("tools")).unwrap();
    fixture
}

fn lsp_process(fixture: &Fixture, program: impl AsRef<Path>) -> Command {
    let mut command = Command::new(program.as_ref());
    let tools = std::env::join_paths([fixture.0.join("tools")]).unwrap();
    command
        .current_dir(&fixture.0)
        .env("HOME", &fixture.0)
        .env("PATH", tools);
    command
}

fn lsp(fixture: &Fixture) -> Command {
    let mut command = lsp_process(fixture, env!("CARGO_BIN_EXE_pear"));
    command.arg("lsp");
    command
}

fn check_lsp(command: &mut Command, code: i32, message: &str) {
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(code), "{command:?}: {output:?}");
    let stream = if code == 0 {
        &output.stdout
    } else {
        &output.stderr
    };
    assert!(
        String::from_utf8_lossy(stream).contains(message),
        "{command:?}: {output:?}"
    );
}

#[test]
fn lsp_help_and_usage_errors_explain_how_to_install() {
    let fixture = lsp_fixture();
    for args in [&["--help"][..], &["install", "-h"]] {
        check_lsp(lsp(&fixture).args(args), 0, "pear lsp install");
    }
    for (args, message) in [
        (&["start"][..], "Unknown lsp command: start"),
        (
            &["install", "--other"],
            "Unknown option for lsp install: --other",
        ),
        (
            &["install", "--vsix", "--force"],
            "Missing value after --vsix",
        ),
        (
            &["install", "--vsix", "x.vsix", "--no-editor"],
            "cannot be combined",
        ),
    ] {
        check_lsp(lsp(&fixture).args(args), 2, message);
    }
}

fn assert_lsp_session(command: &mut Command) {
    use std::process::Stdio;
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for body in [
        r#"{"jsonrpc":"2.0","id":7,"method":"initialize","params":{"capabilities":{}}}"#,
        r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":8,"method":"shutdown"}"#,
        r#"{"jsonrpc":"2.0","method":"exit"}"#,
    ] {
        write!(input, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let mut frames = std::str::from_utf8(&output.stdout).unwrap();
    let mut response = || {
        let (header, rest) = frames.split_once("\r\n\r\n").unwrap();
        let length = header
            .strip_prefix("Content-Length: ")
            .unwrap()
            .parse()
            .unwrap();
        let (body, remaining) = rest.split_at(length);
        frames = remaining;
        serde_json::from_str::<serde_json::Value>(body).unwrap()
    };
    let init = response();
    assert_eq!(init["id"], 7);
    assert_eq!(init["result"]["serverInfo"]["name"], "pear-lsp");
    assert_eq!(init["result"]["capabilities"]["inlayHintProvider"], true);
    assert_eq!(
        response(),
        serde_json::json!({"jsonrpc":"2.0","id":8,"result":null})
    );
    assert!(frames.is_empty(), "{frames}");
}

#[test]
fn lsp_serves_requests_over_stdio_with_or_without_serve() {
    let fixture = lsp_fixture();
    assert_lsp_session(&mut lsp(&fixture));
    assert_lsp_session(lsp(&fixture).arg("serve"));

    let malformed = fixture.write("request", "Content-Length: invalid\r\n\r\n");
    check_lsp(
        lsp(&fixture).stdin(fs::File::open(malformed).unwrap()),
        3,
        "invalid Content-Length",
    );
}

#[test]
fn lsp_install_links_a_working_language_server() {
    let fixture = lsp_fixture();
    let dir = fixture.0.join("tools");
    let pear = dir.join(format!("pear{}", std::env::consts::EXE_SUFFIX));
    fs::copy(env!("CARGO_BIN_EXE_pear"), &pear).unwrap();
    let mut install = lsp_process(&fixture, &pear);
    install.args(["lsp", "install", "--no-editor"]);
    check_lsp(&mut install, 0, "Installed pear-lsp");
    let server = dir.join(format!("pear-lsp{}", std::env::consts::EXE_SUFFIX));
    assert_lsp_session(&mut lsp_process(&fixture, &server));
    check_lsp(&mut install, 0, "already installed");
}

#[test]
fn lsp_install_repairs_broken_servers_and_keeps_working_ones_unless_forced() {
    let fixture = lsp_fixture();
    let dir = fixture.write("bin", "not a directory");
    let mut install = lsp(&fixture);
    install.args(["install", "--no-editor", "--dir"]).arg(&dir);
    check_lsp(&mut install, 3, "Cannot create");
    assert_eq!(fs::read_to_string(&dir).unwrap(), "not a directory");
    fs::remove_file(&dir).unwrap();
    fs::create_dir(&dir).unwrap();
    let server = dir.join(format!("pear-lsp{}", std::env::consts::EXE_SUFFIX));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("../removed-version/pear", &server).unwrap();
        check_lsp(&mut install, 0, "Installed pear-lsp");
        assert_lsp_session(&mut lsp_process(&fixture, &server));
        fs::remove_file(&server).unwrap();
    }
    fs::write(&server, "#!/bin/sh\necho 'not a language server'\n").unwrap();
    #[cfg(unix)]
    fs::set_permissions(&server, fs::Permissions::from_mode(0o700)).unwrap();
    check_lsp(&mut install, 0, "not on PATH");
    assert_lsp_session(&mut lsp_process(&fixture, &server));
    check_lsp(&mut install, 0, "already installed");
    check_lsp(install.arg("--force"), 0, "Installed pear-lsp");
    assert_lsp_session(&mut lsp_process(&fixture, &server));

    fs::remove_file(&server).unwrap();
    fs::create_dir(&server).unwrap();
    check_lsp(&mut install, 3, "Cannot replace");
    assert!(server.is_dir());
}

#[cfg(unix)]
#[test]
fn lsp_install_reports_the_target_when_the_directory_is_read_only() {
    let fixture = lsp_fixture();
    let dir = fixture.0.join("tools");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    // Privileged test runners can write even when all write bits are clear.
    let writable = fs::File::create(dir.join("probe")).is_ok();
    let output = lsp(&fixture)
        .args(["install", "--no-editor", "--dir", "tools"])
        .output()
        .unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    if writable {
        assert!(output.status.success(), "{output:?}");
    } else {
        assert_eq!(output.status.code(), Some(3), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("Cannot install tools/pear-lsp"));
    }
}

#[cfg(unix)]
#[test]
fn lsp_install_discovers_packages_and_respects_editor_state() {
    let fixture = lsp_fixture();
    let mut install = lsp(&fixture);
    install.args(["install", "--dir", "tools"]);
    check_lsp(&mut install, 0, "`code` command was not found");

    let code = fixture.write(
        "tools/code",
        r#"#!/bin/sh
case "$1" in
    --list-extensions)
        printf '%s\n' 'other.extension'
        if [ -s "$HOME/installs" ]; then printf '%s\n' 'DarylCecile.pear-language'; fi ;;
    --install-extension)
        printf '%s\n' "$@" >> "$HOME/installs"
        exit "$INSTALL_STATUS" ;;
    *) exit 2 ;;
esac
"#,
    );
    fs::set_permissions(&code, fs::Permissions::from_mode(0o700)).unwrap();
    let log = fixture.write("installs", "");
    install.env("INSTALL_STATUS", "0");
    fixture.write("unrelated.vsix", "");
    check_lsp(&mut install, 0, "pear lsp install --vsix FILE");
    assert_eq!(fs::read_to_string(&log).unwrap(), "");

    let bundled = fixture
        .write("pear-language-1.0.vsix", "")
        .canonicalize()
        .unwrap();
    check_lsp(&mut install, 0, "Installed the Pear extension in code");
    let mut expected = format!("--install-extension\n{}\n--force\n", bundled.display());
    assert_eq!(fs::read_to_string(&log).unwrap(), expected);
    check_lsp(&mut install, 0, "already installed in code");
    assert_eq!(fs::read_to_string(&log).unwrap(), expected);

    install.args(["--vsix", "custom build.vsix"]);
    check_lsp(&mut install, 3, "Cannot find custom build.vsix");
    fixture.write("custom build.vsix", "");
    for (status, exit, message) in [
        ("0", 0, "Installed the Pear extension in code"),
        ("1", 3, "code could not install custom build.vsix"),
    ] {
        check_lsp(install.env("INSTALL_STATUS", status), exit, message);
        expected.push_str("--install-extension\ncustom build.vsix\n--force\n");
        assert_eq!(fs::read_to_string(&log).unwrap(), expected);
    }

    fs::set_permissions(code, fs::Permissions::from_mode(0o600)).unwrap();
    check_lsp(&mut install, 3, "Cannot run code");
    assert_eq!(fs::read_to_string(&log).unwrap(), expected);
}

#[test]
fn environment_secrets_stay_redacted_and_output_streams_keep_raw_bytes() {
    let fixture = Fixture::new();
    fixture.write(
        "main.pr",
        r#"
import std.cli as cli
import std.env as env

let token = try env.get("PEAR_TEST_TOKEN")
log(token)
log(token.use() == "a=b")
try cli.write_stdout(try Bytes.from_list([0, 255]))
try cli.write_stderr("problem".bytes())
"#,
    );
    let output = Command::new(env!("CARGO_BIN_EXE_pear"))
        .args(["compile", "main.pr", "--output", "program"])
        .current_dir(&fixture.0)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let output = Command::new(fixture.0.join("program"))
        .env("PEAR_TEST_TOKEN", "a=b")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"[env.PEAR_TEST_TOKEN]\ntrue\n\0\xff");
    assert_eq!(output.stderr, b"problem");
}
