use pear_core::{
    SourceFile,
    contracts::{BuildOptions, CheckResult, ModuleUnit, Target},
};
use std::{collections::BTreeMap, fs, path::PathBuf, process::Command};

#[test]
fn a_body_error_cancels_and_joins_a_running_sibling() {
    if std::env::var_os("PEAR_SCOPE_FAILURE_CHILD").is_none() {
        let output = Command::new(if cfg!(target_os = "macos") {
            "gtimeout"
        } else {
            "timeout"
        })
        .args(["60s"])
        .arg(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_body_error_cancels_and_joins_a_running_sibling",
            "--nocapture",
        ])
        .env("PEAR_SCOPE_FAILURE_CHILD", "1")
        .output()
        .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let source = SourceFile::new(
        "scope-body-error.pr",
        r#"
class Problem {
  construct(message: String) {}
  destruct() { log("drop") }
}
fn spin() { while true {} }
scope {
  let sibling = spawn spin()
  try Err(Problem("body"))
}
log("unreachable")
"#,
    );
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
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/backend-scope-failure")
        .join(std::process::id().to_string());
    let options = BuildOptions {
        target: Target::Jit,
        output: Some(root.join("program")),
        cache_dir: root.join("cache"),
        ..Default::default()
    };
    let jit = pear_backend::run(&result, &[], &options).unwrap();
    assert_ne!(jit.exit_code, 0);
    assert_eq!(jit.stdout, "drop\n");
    assert!(jit.stderr.contains("body"), "{}", jit.stderr);
    assert!(!jit.stderr.contains("task cancelled"), "{}", jit.stderr);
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
    assert_eq!(String::from_utf8(output.stdout).unwrap(), jit.stdout);
    assert_eq!(String::from_utf8(output.stderr).unwrap(), jit.stderr);
    fs::remove_dir_all(root).unwrap();
}
