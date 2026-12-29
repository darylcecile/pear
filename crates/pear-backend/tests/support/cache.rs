use super::*;

#[test]
fn cache_hits_skip_clang_and_runtime_family_or_abi_changes_compile_again() {
    let tools = toolchain::discover_toolchain(false).unwrap();
    let options = BuildOptions {
        cache_dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/backend-cache-unit"),
        ..Default::default()
    };
    let work = WorkDir::new(&options).unwrap();
    let mut options = options;
    options.cache_dir = work.path.join("retained");
    let mut cache = Cache::new(&tools, &options, false).unwrap();
    let first = crate::runtime_flags(false, false, false, "0");
    let second = crate::runtime_flags(false, false, false, "FAMILY_STRING");
    let (path, compiled) = cache.runtime(&first, &work.path).unwrap();
    assert!(compiled);
    let bytes = fs::read(&path).unwrap();
    let clang = cache.tools.clang.clone();
    cache.tools.clang = "/nonexistent/clang-must-not-run".into();
    let (reused, compiled) = cache.runtime(&first, &work.path).unwrap();
    assert!(!compiled);
    assert_eq!(reused, path);
    assert_eq!(fs::read(&reused).unwrap(), bytes);
    assert!(cache.runtime(&second, &work.path).is_err());
    cache.tools.clang = clang;
    let (changed, compiled) = cache.runtime(&second, &work.path).unwrap();
    assert!(compiled);
    assert_ne!(changed, path);
    cache.identity.update(b"changed-runtime-ABI");
    let (abi, compiled) = cache.runtime(&first, &work.path).unwrap();
    assert!(compiled);
    assert_ne!(abi, path);
}

#[test]
fn jit_caches_the_runtime_family_reached_through_a_method_value() {
    use pear_core::{
        SourceFile,
        contracts::{CheckResult, ModuleUnit},
    };
    let tools = toolchain::discover_toolchain(false).unwrap();
    let mut options = BuildOptions {
        target: Target::Jit,
        cache_dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/backend-cache-unit"),
        ..Default::default()
    };
    let work = WorkDir::new(&options).unwrap();
    options.cache_dir = work.path.join("retained");
    let cache = Cache::new(&tools, &options, false).unwrap();
    let minimal = crate::runtime_flags(false, false, false, "0");
    let (ir, compiled) = cache.runtime(&minimal, &work.path).unwrap();
    assert!(compiled);
    let context = Context::new();
    let runtime = context.read(&ir).unwrap();
    let function =
        unsafe { llvm_sys::core::LLVMGetNamedFunction(runtime.raw, c"pear_call".as_ptr()) };
    assert!(!function.is_null());

    let source = SourceFile::new(
        "label.pr",
        "let clean = String.trim\nlog(clean(\"  pear  \"))",
    );
    let program = pear_parser::parse(&source).unwrap();
    let program = pear_checker::check(ModuleUnit { source, program }, Default::default());
    let checked = CheckResult {
        proofs: pear_verifier::verify(&program, 100_000),
        program,
        diagnostics: vec![],
        reused: vec![],
        repeated: vec![],
    };
    let result = crate::run(&checked, &[], &options).unwrap();
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    assert_eq!(result.stdout, "pear\n");
    assert!(result.compiled_functions.iter().any(|f| f == "String.trim"));
    let strings = crate::runtime_flags(false, false, false, "FAMILY_STRING");
    let (text, compiled) = cache.runtime(&strings, &work.path).unwrap();
    assert!(
        !compiled,
        "ORC must cache only the reachable runtime families"
    );
    assert_ne!(text, ir);
    fs::write(text, "truncated runtime").unwrap();
    let errors = crate::run(&checked, &[], &options).unwrap_err();
    assert_eq!(errors[0].code, "P500");
    assert!(errors[0].message.contains("bitcode parse failed"));
}

#[test]
fn transitive_body_edits_invalidate_an_unchanged_caller_object() {
    use pear_core::{SourceFile, contracts::ModuleUnit};
    use std::collections::BTreeMap;
    let lower = |prefix: &str, value: u8| {
        let source = SourceFile::new(
            "dependencies.pr",
            format!(
                "{prefix}fn child() -> Nat {{ {value} }}\n\
                 fn caller() -> Nat {{ child() }}\n\
                 let add = fn(n: Nat) -> Nat {{ n + 1 }}\n\
                 log(add(caller()))"
            ),
        );
        let program = pear_parser::parse(&source).unwrap();
        let checked = pear_checker::check(ModuleUnit { source, program }, BTreeMap::new());
        assert!(checked.is_ok(), "{:?}", checked.diagnostics);
        let mut lowered = crate::lower::lower(&checked, false).unwrap();
        lowered.prune();
        lowered
    };
    let before = lower("", 3);
    let shifted = lower("fn unrelated() -> Nat { 0 }\n", 3);
    let after = lower("", 4);
    let caller = "__main__.caller";
    assert_eq!(
        before.functions[caller].fingerprint(false),
        after.functions[caller].fingerprint(false)
    );
    let key = "code:__main__.caller:native";
    assert_ne!(before.dependencies[key], after.dependencies[key]);
    let tools = toolchain::discover_toolchain(false).unwrap();
    let mut options = BuildOptions {
        cache_dir: Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/backend-cache-dependencies"),
        optimize: 2,
        ..Default::default()
    };
    let work = WorkDir::new(&options).unwrap();
    options.cache_dir = work.path.join("artifacts");
    let cache = Cache::new(&tools, &options, false).unwrap();
    let build = |cache: &Cache, program: &Lowered| {
        cache
            .objects(program, &work.path, &work.path.join("program.ll"))
            .unwrap()
            .into_iter()
            .map(|path| {
                let stamp = file_stamp(&fs::metadata(&path).unwrap());
                (path, stamp)
            })
            .collect::<Vec<_>>()
    };
    let old = build(&cache, &before);
    assert_eq!(old, build(&cache, &before));
    assert_eq!(
        old,
        build(&cache, &shifted),
        "unrelated edit moved the code"
    );
    let new = build(&cache, &after);
    for name in [caller, "__main__.child"] {
        let index = before.functions.keys().position(|key| key == name).unwrap();
        assert_ne!(old[index].0, new[index].0, "{name}");
    }
    assert_eq!(old.last(), new.last(), "unchanged registration object");

    options.debug = true;
    let debug = Cache::new(&tools, &options, false).unwrap();
    let caller = before
        .functions
        .keys()
        .position(|key| key == caller)
        .unwrap();
    assert_ne!(
        build(&debug, &before)[caller].0,
        build(&debug, &shifted)[caller].0,
        "debug objects must carry the new source locations"
    );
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
    let flags = crate::runtime_flags(false, false, false, "0");
    let (old, compiled) = before.runtime(&flags, &work.path).unwrap();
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
    let (new, compiled) = after.runtime(&flags, &work.path).unwrap();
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
    let source = runtime_dir().join("pear_runtime.c");
    let key = cache.key(&source.to_string_lossy(), "runtime", "");
    let artifact = cache.root.join(format!("{key}.o"));
    fs::create_dir(&artifact).unwrap();
    assert!(cache.runtime(&[], &work.path).is_err());
    assert!(artifact.is_dir());
    fs::remove_dir(&artifact).unwrap();
    let inaccessible = work.path.join("not-a-directory");
    fs::write(&inaccessible, "file").unwrap();
    assert!(cache.runtime(&[], &inaccessible).is_err());
    assert!(!artifact.exists());
    let mut unavailable = tools;
    unavailable.llvm_library = work.path.join("removed-LLVM.so");
    assert!(Cache::new(&unavailable, &options, false).is_err());
    options.cache_dir = work.path.join("not-a-directory");
    fs::write(&options.cache_dir, "file").unwrap();
    assert!(Cache::new(&cache.tools, &options, false).is_err());
}

#[test]
fn interrupted_object_build_recovers_from_cached_bitcode() {
    use pear_core::{SourceFile, contracts::ModuleUnit};
    let source = SourceFile::new("answer.pr", "log(42)");
    let program = pear_parser::parse(&source).unwrap();
    let checked = pear_checker::check(ModuleUnit { source, program }, Default::default());
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    let mut program = crate::lower::lower(&checked, false).unwrap();
    program.prune();

    let mut options = BuildOptions {
        cache_dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/backend-cache-io"),
        ..Default::default()
    };
    let work = WorkDir::new(&options).unwrap();
    options.cache_dir = work.path.join("cache");
    let tools = toolchain::discover_toolchain(false).unwrap();
    let cache = Cache::new(&tools, &options, false).unwrap();
    let missing = work.path.join("missing");
    let ir = work.path.join("program.ll");
    let failure = cache.objects(&program, &missing, &ir).unwrap_err();
    assert!(failure[0].message.contains("cannot write LLVM bitcode"));
    assert!(!ir.exists());

    let objects = cache.objects(&program, &work.path, &ir).unwrap();
    let first = &objects[0];
    let bitcode = first.with_extension("bc");
    let stamp = file_stamp(&fs::metadata(&bitcode).unwrap());
    fs::remove_file(first).unwrap();
    fs::remove_file(&ir).unwrap();
    let failure = cache.objects(&program, &missing, &ir).unwrap_err();
    assert!(failure[0].message.contains("object emission failed"));
    assert!(!first.exists() && !ir.exists());
    let failure = cache
        .objects(&program, &work.path, &missing.join("program.ll"))
        .unwrap_err();
    assert!(failure[0].message.contains("IR output failed"));
    assert_eq!(objects, cache.objects(&program, &work.path, &ir).unwrap());
    assert_eq!(stamp, file_stamp(&fs::metadata(bitcode).unwrap()));
    assert!(fs::metadata(first).unwrap().len() > 0);
    assert!(
        fs::read_to_string(ir)
            .unwrap()
            .contains("define i32 @main(")
    );
}
