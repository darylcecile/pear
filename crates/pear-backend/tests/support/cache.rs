use super::*;
use crate::WorkDir;

#[test]
fn cache_hits_skip_clang_and_body_or_abi_changes_compile_again() {
    let tools = toolchain::discover_toolchain(false).unwrap();
    let options = BuildOptions {
        cache_dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/backend-cache-unit"),
        ..Default::default()
    };
    let work = WorkDir::new(&options).unwrap();
    let mut options = options;
    options.cache_dir = work.path.join("retained");
    let mut cache = Cache::new(&tools, &options).unwrap();
    let first = "int sum(int x,int y){return x+y;}";
    let (path, compiled) = cache.artifact(first, "o", &work.path).unwrap();
    assert!(compiled);
    let bytes = fs::read(&path).unwrap();
    let clang = cache.tools.clang.clone();
    cache.tools.clang = "/nonexistent/clang-must-not-run".into();
    let (reused, compiled) = cache.artifact(first, "o", &work.path).unwrap();
    assert!(!compiled);
    assert_eq!(reused, path);
    assert_eq!(fs::read(&reused).unwrap(), bytes);
    assert!(
        cache
            .artifact("int sum(int x,int y){return x-y;}", "o", &work.path)
            .is_err()
    );
    cache.tools.clang = clang;
    let (changed, compiled) = cache
        .artifact("int sum(int x,int y){return x-y;}", "o", &work.path)
        .unwrap();
    assert!(compiled);
    assert_ne!(changed, path);
    cache.identity.extend(b"changed-runtime-ABI");
    let (abi, compiled) = cache.artifact(first, "o", &work.path).unwrap();
    assert!(compiled);
    assert_ne!(abi, path);
    let (ir, compiled) = cache.artifact(first, "ll", &work.path).unwrap();
    assert!(compiled);
    assert!(fs::read_to_string(ir).unwrap().contains("define "));
    let (dependent, compiled) = cache
        .dependent_artifact(first, "o", "callee-body-v1", &work.path)
        .unwrap();
    assert!(compiled);
    cache.tools.clang = "/nonexistent/clang-must-not-run".into();
    assert!(
        !cache
            .dependent_artifact(first, "o", "callee-body-v1", &work.path)
            .unwrap()
            .1
    );
    assert!(
        cache
            .dependent_artifact(first, "o", "callee-body-v2", &work.path)
            .is_err()
    );
    assert!(dependent.is_file());
}

#[test]
fn transitive_body_edits_invalidate_an_unchanged_caller_object() {
    use pear_core::{SourceFile, contracts::ModuleUnit};
    use std::collections::BTreeMap;
    let lower = |value: u8| {
        let source = SourceFile::new(
            "dependencies.pr",
            format!(
                "fn child() -> Nat {{ {value} }}\nfn caller() -> Nat {{ child() }}\nlog(caller())"
            ),
        );
        let program = pear_parser::parse(&source).unwrap();
        let checked = pear_checker::check(ModuleUnit { source, program }, BTreeMap::new());
        assert!(checked.is_ok(), "{:?}", checked.diagnostics);
        crate::lower::lower(&checked).unwrap()
    };
    let before = lower(3);
    let after = lower(4);
    let source = &before.functions["__main__.caller"].source;
    assert_eq!(source, &after.functions["__main__.caller"].source);
    let key = "code:__main__.caller:native";
    assert_ne!(before.dependencies[key], after.dependencies[key]);
    let tools = toolchain::discover_toolchain(false).unwrap();
    let mut options = BuildOptions {
        cache_dir: Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/backend-cache-dependencies"),
        ..Default::default()
    };
    let work = WorkDir::new(&options).unwrap();
    options.cache_dir = work.path.join("artifacts");
    let cache = Cache::new(&tools, &options).unwrap();
    let (old, compiled) = cache
        .dependent_artifact(source, "o", &before.dependencies[key], &work.path)
        .unwrap();
    assert!(compiled);
    assert!(
        !cache
            .dependent_artifact(source, "o", &before.dependencies[key], &work.path)
            .unwrap()
            .1
    );
    let (new, compiled) = cache
        .dependent_artifact(source, "o", &after.dependencies[key], &work.path)
        .unwrap();
    assert!(compiled);
    assert_ne!(old, new);
}

#[test]
fn compiler_bytes_invalidate_with_the_same_path_and_version() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let mut tools = toolchain::discover_toolchain(false).unwrap();
    let mut options = BuildOptions {
        cache_dir: Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/backend-cache-compiler"),
        ..Default::default()
    };
    let work = WorkDir::new(&options).unwrap();
    options.cache_dir = work.path.join("artifacts");
    let compiler = work.path.join("clang");
    // Change a forwarding script, not a signed Mach-O executable.
    std::os::unix::fs::symlink(
        tools.clang.canonicalize().unwrap(),
        compiler.with_extension("real"),
    )
    .unwrap();
    fs::write(&compiler, "#!/bin/sh\nexec \"$0.real\" \"$@\"\n").unwrap();
    fs::set_permissions(&compiler, fs::Permissions::from_mode(0o755)).unwrap();
    tools.clang = compiler.clone();
    let before = Cache::new(&tools, &options).unwrap();
    let source = "int unchanged(void){return 55;}";
    let (old, compiled) = before.artifact(source, "o", &work.path).unwrap();
    assert!(compiled);
    let version = execute(Command::new(&compiler).arg("--version"))
        .unwrap()
        .stdout;
    fs::OpenOptions::new()
        .append(true)
        .open(&compiler)
        .unwrap()
        .write_all(b"# compiler-content-regression\n")
        .unwrap();
    assert_eq!(
        version,
        execute(Command::new(&compiler).arg("--version"))
            .unwrap()
            .stdout
    );
    let after = Cache::new(&tools, &options).unwrap();
    let (new, compiled) = after.artifact(source, "o", &work.path).unwrap();
    assert!(compiled);
    assert_ne!(old, new);
}

#[test]
fn cache_io_failures_do_not_publish_an_artifact() {
    let tools = toolchain::discover_toolchain(false).unwrap();
    let mut options = BuildOptions {
        cache_dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/backend-cache-io"),
        ..Default::default()
    };
    let work = WorkDir::new(&options).unwrap();
    options.cache_dir = work.path.join("artifacts");
    let cache = Cache::new(&tools, &options).unwrap();
    let source = "int io_test(void){return 7;}";
    let key = cache.key(source, "o", "");
    let artifact = cache.root.join(format!("{key}.o"));
    fs::create_dir(&artifact).unwrap();
    assert!(cache.artifact(source, "o", &work.path).is_err());
    assert!(artifact.is_dir());
    fs::remove_dir(&artifact).unwrap();
    let input = cache.root.join(format!("{key}.c"));
    fs::remove_file(&input).unwrap();
    fs::create_dir(&input).unwrap();
    assert!(cache.artifact(source, "o", &work.path).is_err());
    assert!(!artifact.exists());
    let mut unavailable = tools;
    unavailable.llvm_library = work.path.join("removed-LLVM.so");
    assert!(Cache::new(&unavailable, &options).is_err());
    options.cache_dir = work.path.join("not-a-directory");
    fs::write(&options.cache_dir, "file").unwrap();
    assert!(Cache::new(&cache.tools, &options).is_err());
}
