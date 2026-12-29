use super::*;

#[test]
fn live_output_writes_each_line_once_without_capturing_it() {
    if std::env::var_os("PEAR_LIVE_OUTPUT_CHILD").is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env("PEAR_LIVE_OUTPUT_CHILD", "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert_eq!(stdout.matches("Your name?\n").count(), 1, "{stdout}");
        return;
    }
    let result = checked(r#"log("Your name?")"#);
    let directory = Directory::new();
    let live =
        pear_backend::run_with_output(&result, &[], &directory.options(Target::Jit), true).unwrap();
    assert_eq!(live.exit_code, 0, "{}", live.stderr);
    assert_eq!(live.stdout, "");
}

#[test]
fn arguments_are_per_invocation_and_preserve_boundaries_on_all_targets() {
    let result = checked(
        r#"
import std.cli as cli
let read_args = cli.args
var first = read_args()
if len(first) > 0 { first[0] = "changed" }
let values: List[String] = cli.args()
log(len(values))
for value in values { log("[" + value + "]") }
"#,
    );
    let directory = Directory::new();
    let arguments = ["--json", "--", "", " a b ", "🍐", "--json"];
    let expected = "6\n[--json]\n[--]\n[]\n[ a b ]\n[🍐]\n[--json]\n";
    let options = directory.options(Target::Jit);
    let jit = pear_backend::run(&result, &arguments.map(String::from), &options).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, expected);
    assert!(jit.compiled_functions.iter().any(|s| s == "std.cli.args"));
    let artifacts = || {
        fs::read_dir(options.cache_dir.join("llvm-artifacts"))
            .unwrap()
            .count()
    };
    let before = artifacts();
    let empty = pear_backend::run(&result, &[], &options).unwrap();
    assert_eq!(empty.exit_code, 0, "{}", empty.stderr);
    assert_eq!(empty.stdout, "0\n");
    assert_eq!(artifacts(), before, "arguments must not change cached code");

    for target in [Target::Native, Target::Wasm] {
        let artifact = pear_backend::compile(&result, &directory.options(target)).unwrap();
        let mut program = if target == Target::Wasm {
            let mut host = Command::new(
                std::env::var_os("PEAR_WASM_HOST").unwrap_or_else(|| "wasmtime".into()),
            );
            host.arg(&artifact.path);
            host
        } else {
            Command::new(&artifact.path)
        };
        let empty = program.output().unwrap();
        assert!(empty.status.success(), "{empty:?}");
        assert_eq!(empty.stdout, b"0\n");
        let output = program.args(arguments).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, expected.as_bytes());

        #[cfg(unix)]
        if target == Target::Native {
            use std::os::unix::ffi::OsStrExt;
            let invalid = program
                .arg(std::ffi::OsStr::from_bytes(b"\xff"))
                .output()
                .unwrap();
            assert_eq!(invalid.status.code(), Some(1));
            assert!(invalid.stdout.is_empty());
            assert!(String::from_utf8(invalid.stderr).unwrap().contains("UTF-8"));
        }
    }
}

#[test]
fn child_tasks_see_the_program_arguments() {
    let result = checked(
        r#"
import std.cli as cli
scope {
  let child = spawn cli.args()
  log(await child)
}
"#,
    );
    let directory = Directory::new();
    let jit =
        pear_backend::run(&result, &["child".into()], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, "[child]\n");
    let artifact = pear_backend::compile(&result, &directory.options(Target::Native)).unwrap();
    let output = Command::new(artifact.path).arg("child").output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"[child]\n");
}
