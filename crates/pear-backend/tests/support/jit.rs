use super::*;
use pear_core::{SourceFile, contracts::ModuleUnit};

fn compiler() -> Compiler {
    let tools = toolchain::discover_toolchain(false).unwrap();
    let mut options = BuildOptions {
        target: Target::Jit,
        cache_dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/backend-jit-unit"),
        ..Default::default()
    };
    let work = WorkDir::new(&options).unwrap();
    options.cache_dir = work.path.join("cache");
    let source = SourceFile::new(
        "sum.pr",
        "fn sum(a: Int, b: Int) -> Int { a + b }\nfn broken() -> Nat { 5 }\nlog(sum(19, 23))\nlog(broken())",
    );
    let program = pear_parser::parse(&source).unwrap();
    let checked = pear_checker::check(ModuleUnit { source, program }, BTreeMap::new());
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    let mut program = lower::lower(&checked, true).unwrap();
    program.prune();
    Compiler {
        engine: Engine::new(&tools, None).unwrap(),
        cache: Cache::new(&tools, &options, false).unwrap(),
        work,
        program,
        compiled: BTreeMap::new(),
    }
}

fn corrupt(compiler: &Compiler) -> std::path::PathBuf {
    let context = Context::new();
    let function = &compiler.program.functions["__main__.broken"];
    compiler
        .cache
        .jit_module(
            &context,
            &compiler.program,
            Some((function, Part::Full)),
            &compiler.work.path,
        )
        .unwrap();
    let cached = fs::read_dir(compiler.work.path.join("cache/llvm-artifacts"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "bc"))
        .unwrap();
    fs::write(&cached, "not LLVM IR").unwrap();
    cached
}

#[test]
fn orc_materialization_reuses_address_and_reports_ir_failures() {
    let mut compiler = compiler();
    let cached = corrupt(&compiler);
    compiler
        .bootstrap(&runtime_flags(false, false, false, "0"))
        .unwrap();
    let direct = compiler.variant("__main__.sum", "d").unwrap();
    let boxed = &compiler.program.functions["__main__.sum"].symbol;
    assert!(compiler.engine.lookup(boxed).is_err());
    let address = compiler.materialize("__main__.sum").unwrap();
    assert_eq!(compiler.variant("__main__.sum", "d").unwrap(), direct);
    unsafe {
        let new: unsafe extern "C" fn() -> *mut c_void =
            std::mem::transmute(compiler.engine.lookup("pear_context_new").unwrap() as usize);
        let int: unsafe extern "C" fn(i64) -> *mut c_void =
            std::mem::transmute(compiler.engine.lookup("pear_int").unwrap() as usize);
        let read: unsafe extern "C" fn(*mut c_void, *mut c_void) -> i64 =
            std::mem::transmute(compiler.engine.lookup("pear_as_int").unwrap() as usize);
        let release: unsafe extern "C" fn(*mut c_void, *mut c_void) =
            std::mem::transmute(compiler.engine.lookup("pear_drop").unwrap() as usize);
        let free: unsafe extern "C" fn(*mut c_void) =
            std::mem::transmute(compiler.engine.lookup("pear_context_free").unwrap() as usize);
        let sum: PearFunction = std::mem::transmute(address as usize);
        let ctx = new();
        let args = [int(19), int(23)];
        let result = sum(ctx, args.len(), args.as_ptr());
        assert_eq!(read(ctx, result), 42);
        for value in [args[0], args[1], result] {
            release(ctx, value);
        }
        free(ctx);
    }
    assert_eq!(compiler.materialize("__main__.sum").unwrap(), address);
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
            .add_ir(&compiler.work.path.join("missing.bc"))
            .is_err()
    );
    let invalid = compiler.work.path.join("invalid.bc");
    fs::write(&invalid, "not LLVM IR").unwrap();
    assert!(
        compiler.engine.add_ir(&invalid).unwrap_err()[0]
            .message
            .contains("bitcode parse failed")
    );
    use std::os::unix::ffi::OsStringExt;
    let nul = std::path::PathBuf::from(std::ffi::OsString::from_vec(b"invalid\0.bc".to_vec()));
    assert!(compiler.engine.add_ir(&nul).is_err());
    assert!(compiler.materialize("__main__.broken").is_err());
    let context = Context::new();
    let machine = llvm::Machine::new(&BuildOptions::default()).unwrap();
    let module = machine.module(&context, "wrong-export").unwrap();
    module.write_bitcode(&cached).unwrap();
    assert!(
        compiler.materialize("__main__.broken").unwrap_err()[0]
            .message
            .contains("not found")
    );
    assert_eq!(compiler.compiled.len(), 1);
}

#[test]
fn invalid_blocks_fail_before_optimization_and_duplicate_exports_fail_at_link() {
    use llvm_sys::core::*;
    let context = Context::new();
    let machine = llvm::Machine::new(&BuildOptions::default()).unwrap();
    let mut module = machine.module(&context, "bad-block").unwrap();
    let work = WorkDir::new(&BuildOptions {
        cache_dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/backend-jit-unit"),
        ..Default::default()
    })
    .unwrap();
    let path = work.path.join("example.bc");
    unsafe {
        let ctx = LLVMGetModuleContext(module.raw);
        let ty = LLVMFunctionType(LLVMVoidTypeInContext(ctx), ptr::null_mut(), 0, 0);
        let function = LLVMAddFunction(module.raw, c"example".as_ptr(), ty);
        let block = LLVMAppendBasicBlockInContext(ctx, function, c"start".as_ptr());
        let diagnostic = &machine.optimize(&module).unwrap_err()[0];
        assert_eq!(diagnostic.code, "P500");
        assert!(diagnostic.message.contains("terminator"), "{diagnostic:?}");
        module.write_bitcode(&path).unwrap();
        let cached = context.read(&path).err().unwrap();
        assert_eq!(cached[0].code, "P500");
        assert!(cached[0].message.contains("terminator"), "{cached:?}");
        let builder = LLVMCreateBuilderInContext(ctx);
        LLVMPositionBuilderAtEnd(builder, block);
        LLVMBuildRetVoid(builder);
        LLVMDisposeBuilder(builder);
    }
    machine.optimize(&module).unwrap();
    module.write_bitcode(&path).unwrap();
    let other = Context::new();
    let foreign = other.read(&path).unwrap();
    let errors = module.link(foreign).unwrap_err();
    assert_eq!(errors[0].code, "P500");
    assert!(errors[0].message.contains("different contexts"));
    let duplicate = context.read(&path).unwrap();
    assert!(
        module.link(duplicate).unwrap_err()[0]
            .message
            .contains("example")
    );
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
    let compiler = compiler();
    corrupt(&compiler);
    let mut state = ResolverState {
        compiler: Mutex::new(compiler),
        fail: collect_error,
    };
    let mut errors = Mutex::new(Vec::<String>::new());
    let context = (&mut errors as *mut Mutex<Vec<String>>).cast();
    let user = (&mut state as *mut ResolverState).cast();
    unsafe {
        assert!(resolve(context, c"absent".as_ptr(), user).is_none());
        assert!(resolve(context, c"__main__.broken".as_ptr(), user).is_none());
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
    assert!(
        compiler
            .bootstrap(&["-invalid-compiler-option".into()])
            .is_err()
    );
    let invalid_library = compiler.work.path.join("not-a-library.so");
    fs::write(&invalid_library, "not a shared object").unwrap();
    let mut tools = toolchain::discover_toolchain(false).unwrap();
    assert!(Engine::new(&tools, Some(&invalid_library)).is_err());
    tools.llvm_library = invalid_library;
    assert!(
        Engine::new(&tools, None).err().unwrap()[0]
            .message
            .contains("cannot load")
    );
    let file = compiler.work.path.join("not-directory");
    fs::write(&file, "file").unwrap();
    let original = compiler.work.path.clone();
    compiler.work.path = file;
    assert!(compiler.bootstrap(&[]).is_err());
    compiler.work.path = original;
}

#[test]
#[cfg(target_os = "linux")]
fn engine_rejects_an_unloadable_runtime_dependency() {
    if std::env::var_os("PEAR_MISSING_RUNTIME_LIBRARY").is_some() {
        let tools = toolchain::discover_toolchain(false).unwrap();
        assert!(
            Engine::new(&tools, None).err().unwrap()[0]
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
