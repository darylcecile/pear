use pear_core::{
    SourceFile,
    ast::{ModelDecl, Stmt, StmtKind},
    contracts::{BuildOptions, CheckResult, ModuleUnit, Target},
};
use std::{
    collections::BTreeMap,
    fs,
    os::unix::{ffi::OsStringExt, fs::symlink},
    path::{Path, PathBuf},
    process::Command,
};

fn checked() -> CheckResult {
    let source = SourceFile::new("output.pr", "log(55)");
    let program = pear_parser::parse(&source).unwrap();
    let program = pear_checker::check(ModuleUnit { source, program }, BTreeMap::new());
    assert!(program.is_ok());
    CheckResult {
        program,
        proofs: vec![],
        diagnostics: vec![],
        reused: vec![],
        repeated: vec![],
    }
}

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/backend-io-tests")
            .join(format!(
                "{}-{}",
                std::process::id(),
                std::thread::current().name().unwrap()
            ));
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }
    fn options(&self) -> BuildOptions {
        BuildOptions {
            target: Target::Native,
            cache_dir: self.0.join("cache"),
            output: Some(self.0.join("program")),
            ..Default::default()
        }
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn missing_required_proof_and_aot_recording_never_create_outputs() {
    let mut result = checked();
    let directory = Directory::new();
    let mut options = directory.options();
    options.record_path = Some(directory.0.join("capture"));
    assert!(
        pear_backend::compile(&result, &options).unwrap_err()[0]
            .message
            .contains("recording")
    );
    options.record_path = None;
    result.program.entry.program.statements.push(Stmt::new(
        StmtKind::Model(ModelDecl {
            name: "Required".into(),
            state: "Machine".into(),
            properties: vec![],
            required: true,
        }),
        Default::default(),
    ));
    assert!(
        pear_backend::run(&result, &[], &options).unwrap_err()[0]
            .message
            .contains("no matching proved")
    );
    assert!(pear_backend::compile(&result, &options).is_err());
    assert!(!options.output.unwrap().exists());
}

#[test]
fn source_alias_and_recording_alias_are_never_overwritten() {
    let directory = Directory::new();
    let source = directory.0.join("source.json");
    fs::write(&source, "log(55)").unwrap();
    let alias = directory.0.join("alias.json");
    symlink(&source, &alias).unwrap();
    let mut result = checked();
    result.program.entry.source.path = source.to_string_lossy().into();
    let mut options = directory.options();
    options.output = Some(alias.clone());
    assert!(
        pear_backend::compile(&result, &options).unwrap_err()[0]
            .message
            .contains("overwrite")
    );
    options.record_path = Some(alias);
    assert!(
        pear_backend::run(&result, &[], &options).unwrap_err()[0]
            .message
            .contains("overwrite")
    );
    options.record_path = Some(directory.0.join("alias"));
    assert!(
        pear_backend::run(&result, &[], &options).unwrap_err()[0]
            .message
            .contains("overwrite")
    );
    assert_eq!(fs::read_to_string(source).unwrap(), "log(55)");
}

#[test]
fn invalid_output_and_recording_paths_report_io_errors() {
    let result = checked();
    let directory = Directory::new();
    let file = directory.0.join("file");
    fs::write(&file, "unchanged").unwrap();
    let mut options = directory.options();
    options.output = Some(file.join("program"));
    assert!(pear_backend::compile(&result, &options).is_err());
    options.output = Some(directory.0.clone());
    assert!(pear_backend::compile(&result, &options).is_err());
    options.record_path = Some(PathBuf::from(std::ffi::OsString::from_vec(
        b"record\0.json".to_vec(),
    )));
    assert!(
        pear_backend::run(&result, &[], &options).unwrap_err()[0]
            .message
            .contains("NUL")
    );
    options.record_path = None;
    options.cache_dir = file.clone();
    assert!(pear_backend::run(&result, &[], &options).is_err());
    assert_eq!(fs::read_to_string(file).unwrap(), "unchanged");
}

#[test]
fn default_output_names_run_as_native_and_wasi_commands() {
    if std::env::var_os("PEAR_DEFAULT_OUTPUT_CHILD").is_none() {
        let directory = Directory::new();
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "default_output_names_run_as_native_and_wasi_commands",
                "--nocapture",
            ])
            .env("PEAR_DEFAULT_OUTPUT_CHILD", "1")
            .current_dir(&directory.0)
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
    let mut result = checked();
    let mut options = BuildOptions {
        target: Target::Native,
        cache_dir: std::env::current_dir().unwrap().join("cache"),
        ..Default::default()
    };
    for target in [Target::Native, Target::Wasm] {
        options.target = target;
        let artifact = pear_backend::compile(&result, &options).unwrap();
        let output = if target == Target::Native {
            Command::new(std::env::current_dir().unwrap().join(&artifact.path))
                .output()
                .unwrap()
        } else {
            Command::new(std::env::var_os("PEAR_WASM_HOST").unwrap())
                .arg(&artifact.path)
                .output()
                .unwrap()
        };
        assert!(output.status.success());
        assert_eq!(String::from_utf8(output.stdout).unwrap(), "55\n");
    }
    result.program.entry.source.path = "/".into();
    options.target = Target::Native;
    let artifact = pear_backend::compile(&result, &options).unwrap();
    assert_eq!(artifact.path, Path::new("program"));
    assert!(Command::new("./program").status().unwrap().success());
}
