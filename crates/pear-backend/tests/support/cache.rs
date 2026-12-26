use super::*;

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
    let mut cache = Cache::new(&tools, &options, false).unwrap();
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
    cache.identity.update(b"changed-runtime-ABI");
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
        crate::lower::lower(&checked, false).unwrap()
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
    let cache = Cache::new(&tools, &options, false).unwrap();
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
    let before = Cache::new(&tools, &options, false).unwrap();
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
    let after = Cache::new(&tools, &options, false).unwrap();
    let (new, compiled) = after.artifact(source, "o", &work.path).unwrap();
    assert!(compiled);
    assert_ne!(old, new);
}

#[test]
fn tool_digests_reuse_bytes_but_detect_preserved_mtime_and_replacements() {
    let options = BuildOptions {
        cache_dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/backend-tool-digests"),
        ..Default::default()
    };
    let work = WorkDir::new(&options).unwrap();
    let path = work.path.join("tool");
    fs::write(&path, b"original").unwrap();
    let (original, hashed) = tool_digest(&path, &work.path).unwrap();
    assert!(hashed);
    assert_eq!(original.as_slice(), Sha256::digest(b"original").as_slice());
    assert_eq!(tool_digest(&path, &work.path).unwrap(), (original, false));

    let mtime = fs::metadata(&path).unwrap().modified().unwrap();
    // Separate writes on filesystems with coarser timestamp resolution.
    std::thread::sleep(std::time::Duration::from_millis(10));
    fs::write(&path, b"modified").unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(mtime))
        .unwrap();
    let (modified, hashed) = tool_digest(&path, &work.path).unwrap();
    assert!(hashed);
    assert_ne!(modified, original);
    assert_eq!(modified.as_slice(), Sha256::digest(b"modified").as_slice());
    assert_eq!(tool_digest(&path, &work.path).unwrap(), (modified, false));

    let replacement = work.path.join("replacement");
    fs::write(&replacement, b"replaced").unwrap();
    fs::rename(&replacement, &path).unwrap();
    let (replaced, hashed) = tool_digest(&path, &work.path).unwrap();
    assert!(hashed);
    assert_ne!(replaced, modified);
    let link = work.path.join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert_eq!(tool_digest(&link, &work.path).unwrap(), (replaced, false));
    fs::remove_file(&link).unwrap();
    fs::write(&replacement, b"retarget").unwrap();
    std::os::unix::fs::symlink(&replacement, &link).unwrap();
    assert_ne!(tool_digest(&link, &work.path).unwrap().0, replaced);

    fs::remove_file(&path).unwrap();
    assert!(tool_digest(&path, &work.path).is_err());
}

#[test]
fn invalid_tool_digest_records_fail_explicitly_and_concurrent_writers_agree() {
    let options = BuildOptions {
        cache_dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/backend-tool-writers"),
        ..Default::default()
    };
    let work = WorkDir::new(&options).unwrap();
    let path = work.path.join("tool");
    fs::write(&path, [42; 128 * 1024]).unwrap();
    let barrier = std::sync::Barrier::new(4);
    let digests = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    tool_digest(&path, &work.path).unwrap().0
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert!(digests.iter().all(|digest| *digest == digests[0]));
    assert_eq!(tool_digest(&path, &work.path).unwrap(), (digests[0], false));
    let cached = fs::read_dir(&work.path)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.extension()
                .is_some_and(|extension| extension == "sha256")
        })
        .unwrap();
    fs::write(&cached, b"truncated").unwrap();
    let diagnostics = tool_digest(&path, &work.path).unwrap_err();
    assert!(diagnostics[0].message.contains("invalid tool digest cache"));
    fs::remove_file(&cached).unwrap();
    fs::create_dir(&cached).unwrap();
    assert!(tool_digest(&path, &work.path).is_err());
    assert!(tool_digest(&work.path, &work.path).is_err());
    let unavailable = work.path.join("unavailable-digests");
    assert!(tool_digest(&path, &unavailable).is_err());
    assert!(!unavailable.exists());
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
    let cache = Cache::new(&tools, &options, false).unwrap();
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
    assert!(Cache::new(&unavailable, &options, false).is_err());
    options.cache_dir = work.path.join("not-a-directory");
    fs::write(&options.cache_dir, "file").unwrap();
    assert!(Cache::new(&cache.tools, &options, false).is_err());
}
