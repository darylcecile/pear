use super::*;
use crate::lower::Function;

fn compiler() -> Compiler {
    let tools = toolchain::discover_toolchain(false).unwrap();
    let options = BuildOptions {
        target: Target::Jit,
        cache_dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/backend-jit-unit"),
        ..Default::default()
    };
    Compiler {
        engine: Engine::new(&tools).unwrap(),
        cache: Cache::new(&tools, &options, false).unwrap(),
        work: WorkDir::new(&options).unwrap(),
        program: Lowered {
            functions: BTreeMap::new(),
            dependencies: BTreeMap::new(),
        },
        compiled: BTreeMap::new(),
    }
}

#[test]
fn orc_materialization_reuses_address_and_reports_ir_failures() {
    let mut compiler = compiler();
    compiler.program.functions.insert(
        "unit.sum".into(),
        Function {
            name: "unit.sum".into(),
            symbol: "sum".into(),
            modes: "".into(),
            source: "int sum(int left,int right){return left+right;}".into(),
        },
    );
    let address = compiler.materialize("unit.sum").unwrap();
    let sum: unsafe extern "C" fn(i32, i32) -> i32 =
        unsafe { std::mem::transmute(address as usize) };
    assert_eq!(unsafe { sum(19, 23) }, 42);
    assert_eq!(compiler.materialize("unit.sum").unwrap(), address);
    assert_eq!(compiler.compiled.len(), 1);
    assert!(
        compiler.engine.lookup("missing_symbol").unwrap_err()[0]
            .message
            .contains("not found")
    );
    assert!(compiler.engine.lookup("contains\0nul").is_err());
    assert!(
        compiler
            .engine
            .add_ir(&compiler.work.path.join("missing.ll"))
            .is_err()
    );
    let invalid = compiler.work.path.join("invalid.ll");
    fs::write(&invalid, "not LLVM IR").unwrap();
    assert!(
        compiler.engine.add_ir(&invalid).unwrap_err()[0]
            .message
            .contains("expected")
    );
    use std::os::unix::ffi::OsStringExt;
    let nul = std::path::PathBuf::from(std::ffi::OsString::from_vec(b"invalid\0.ll".to_vec()));
    assert!(compiler.engine.add_ir(&nul).is_err());
    let source = "int corrupt_ir_test(void){return 1;}";
    let (cached, _) = compiler
        .cache
        .artifact(source, "ll", &compiler.work.path)
        .unwrap();
    fs::write(&cached, "not LLVM IR").unwrap();
    compiler.program.functions.insert(
        "corrupt".into(),
        Function {
            name: "corrupt".into(),
            symbol: "corrupt_ir_test".into(),
            modes: "".into(),
            source: source.into(),
        },
    );
    assert!(compiler.materialize("corrupt").is_err());
    fs::remove_file(cached).unwrap();
    compiler.program.functions.insert(
        "bad-export".into(),
        Function {
            name: "bad-export".into(),
            symbol: "absent_export".into(),
            modes: "".into(),
            source: "int actual_export(void){return 1;}".into(),
        },
    );
    assert!(
        compiler.materialize("bad-export").unwrap_err()[0]
            .message
            .contains("not found")
    );
    assert_eq!(compiler.compiled.len(), 1);
}

unsafe extern "C" fn collect_error(context: *mut c_void, text: *const c_char) {
    let errors = unsafe { &*context.cast::<Mutex<Vec<String>>>() };
    errors.lock().unwrap().push(
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned(),
    );
}

#[test]
fn lazy_resolver_contains_failures_at_the_c_boundary() {
    let mut compiler = compiler();
    compiler.program.functions.insert(
        "broken".into(),
        Function {
            name: "broken".into(),
            symbol: "broken".into(),
            modes: "".into(),
            source: "this is not valid C".into(),
        },
    );
    let mut state = ResolverState {
        compiler: Mutex::new(compiler),
        fail: collect_error,
    };
    let mut errors = Mutex::new(Vec::<String>::new());
    let context = (&mut errors as *mut Mutex<Vec<String>>).cast();
    let user = (&mut state as *mut ResolverState).cast();
    unsafe {
        assert!(resolve(context, c"absent".as_ptr(), user).is_none());
        assert!(resolve(context, c"broken".as_ptr(), user).is_none());
        assert!(resolve(context, [255u8, 0].as_ptr().cast(), user).is_none());
    }
    {
        let errors = errors.lock().unwrap();
        assert!(errors[0].contains("unknown compiled function absent"));
        assert!(errors[1].contains("failed"));
        assert!(errors[2].contains("UTF-8"));
    }
    assert!(unsafe { resolve(context, c"pear.runtime.maths.abs".as_ptr(), user) }.is_none());
    assert_eq!(
        errors.lock().unwrap().len(),
        3,
        "known runtime primitive fallback must not poison context"
    );
    assert!(unsafe { resolve(context, c"std.maths.abs".as_ptr(), user) }.is_none());
    assert!(errors.lock().unwrap()[3].contains("unknown compiled function std.maths.abs"));
    assert!(state.compiler.lock().unwrap().compiled.is_empty());
    std::thread::scope(|scope| {
        assert!(
            scope
                .spawn(|| {
                    let _guard = state.compiler.lock().unwrap();
                    panic!("simulated interrupted materialization");
                })
                .join()
                .is_err()
        );
    });
    assert!(unsafe { resolve(context, c"absent".as_ptr(), user) }.is_none());
    assert!(errors.lock().unwrap()[4].contains("poisoned"));
}

#[test]
fn compiler_reports_tool_io_and_library_load_failures() {
    let mut compiler = compiler();
    assert!(compiler.module("not valid C").is_err());
    let invalid_library = compiler.work.path.join("not-a-library.so");
    fs::write(&invalid_library, "not a shared object").unwrap();
    let mut tools = toolchain::discover_toolchain(false).unwrap();
    tools.llvm_library = invalid_library;
    assert!(
        Engine::new(&tools).err().unwrap()[0]
            .message
            .contains("cannot load")
    );
    let file = compiler.work.path.join("not-directory");
    fs::write(&file, "file").unwrap();
    let original = compiler.work.path.clone();
    compiler.work.path = file;
    assert!(compiler.module("int inaccessible;").is_err());
    compiler.work.path = original;
}

#[test]
#[cfg(target_os = "linux")]
fn engine_rejects_an_unloadable_runtime_dependency() {
    if std::env::var_os("PEAR_MISSING_RUNTIME_LIBRARY").is_some() {
        let tools = toolchain::discover_toolchain(false).unwrap();
        assert!(
            Engine::new(&tools).err().unwrap()[0]
                .message
                .contains("runtime library")
        );
        return;
    }
    let compiler = compiler();
    fs::write(
        compiler.work.path.join("libcurl.so.4"),
        "invalid shared library",
    )
    .unwrap();
    let mut paths = vec![compiler.work.path.clone()];
    paths.extend(std::env::split_paths(
        &std::env::var_os("LD_LIBRARY_PATH").unwrap_or_default(),
    ));
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "jit::tests::engine_rejects_an_unloadable_runtime_dependency",
            "--nocapture",
        ])
        .env("PEAR_MISSING_RUNTIME_LIBRARY", "1")
        .env("LD_LIBRARY_PATH", std::env::join_paths(paths).unwrap())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
