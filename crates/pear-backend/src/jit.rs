use crate::{
    Result, WorkDir,
    cache::Cache,
    error, io,
    llvm::{self, Context, Module, llvm_error},
    lower::{self, Function, Lowered, Part},
    runtime_flags, toolchain,
};
use llvm_sys::{
    error::{LLVMDisposeErrorMessage, LLVMGetErrorMessage},
    orc2::{lljit::*, *},
    support::{LLVMLoadLibraryPermanently, LLVMSearchForAddressOfSymbol},
};
use pear_core::contracts::{BuildOptions, CheckResult, RunResult, Target, Toolchain};
use std::{
    collections::BTreeMap,
    ffi::{CStr, CString, c_char, c_int, c_void},
    fs,
    path::Path,
    ptr,
    sync::{Mutex, OnceLock},
    time::Instant,
};

#[cfg(test)]
#[path = "../tests/support/jit.rs"]
mod tests;

type PearFunction = unsafe extern "C" fn(*mut c_void, usize, *const *mut c_void) -> *mut c_void;
type Resolver =
    unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_void) -> Option<PearFunction>;
type Bootstrap = unsafe extern "C" fn(
    Resolver,
    *mut c_void,
    *const c_char,
    *const c_char,
    *const c_char,
    usize,
    *const *const c_char,
) -> *mut c_void;
type Finish = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_int) -> c_int;
type Fail = unsafe extern "C" fn(*mut c_void, *const c_char);

struct Engine(LLVMOrcLLJITRef);

impl Engine {
    fn new(tools: &Toolchain, scheduler: Option<&Path>) -> Result<Self> {
        llvm::initialize()?;
        unsafe {
            let library = toolchain::path_cstring(&tools.llvm_library)?;
            if LLVMLoadLibraryPermanently(library.as_ptr()) != 0 {
                return Err(error("cannot load PEAR_LLVM_LIBRARY"));
            }
            // Darwin provides math, pthreads and dynamic loading through libSystem.
            #[cfg(target_os = "macos")]
            let libraries = [c"/usr/lib/libcurl.4.dylib"];
            #[cfg(not(target_os = "macos"))]
            let libraries = [
                c"libm.so.6",
                c"libpthread.so.0",
                c"libdl.so.2",
                c"libcurl.so.4",
            ];
            for library in libraries {
                if LLVMLoadLibraryPermanently(library.as_ptr()) != 0 {
                    return Err(error(format!(
                        "cannot load runtime library {}",
                        library.to_string_lossy()
                    )));
                }
            }
            let mut engine = ptr::null_mut();
            llvm_error(LLVMOrcCreateLLJIT(&mut engine, ptr::null_mut()))?;
            let engine = Self(engine);
            let dylib = LLVMOrcLLJITGetMainJITDylib(engine.0);
            let prefix = LLVMOrcLLJITGetGlobalPrefix(engine.0);

            // Search OpenSSL first: macOS libcurl also exposes incompatible BoringSSL symbols.
            #[cfg(target_os = "macos")]
            let crypto = toolchain::path_cstring(&toolchain::libcrypto())?;
            #[cfg(not(target_os = "macos"))]
            let crypto = c"libcrypto.so.3".to_owned();
            engine.load(&crypto)?;
            if let Some(path) = scheduler {
                engine.load(&toolchain::path_cstring(path)?)?;
            }

            let mut process_generator = ptr::null_mut();
            llvm_error(LLVMOrcCreateDynamicLibrarySearchGeneratorForProcess(
                &mut process_generator,
                prefix,
                None,
                ptr::null_mut(),
            ))?;
            LLVMOrcJITDylibAddGenerator(dylib, process_generator);
            Ok(engine)
        }
    }

    fn load(&self, library: &CStr) -> Result<()> {
        unsafe {
            let mut generator = ptr::null_mut();
            llvm_error(LLVMOrcCreateDynamicLibrarySearchGeneratorForPath(
                &mut generator,
                library.as_ptr(),
                LLVMOrcLLJITGetGlobalPrefix(self.0),
                None,
                ptr::null_mut(),
            ))?;
            LLVMOrcJITDylibAddGenerator(LLVMOrcLLJITGetMainJITDylib(self.0), generator);
            Ok(())
        }
    }

    fn add_ir(&self, path: &Path) -> Result<()> {
        self.add(Context::new().read(path)?)
    }

    fn add(&self, module: Module) -> Result<()> {
        unsafe {
            llvm_error(LLVMOrcLLJITAddLLVMIRModule(
                self.0,
                LLVMOrcLLJITGetMainJITDylib(self.0),
                module.into_thread_safe(),
            ))
        }
    }

    fn lookup(&self, symbol: &str) -> Result<u64> {
        let name = CString::new(symbol).map_err(|_| error("a compiled symbol contains NUL"))?;
        unsafe {
            let mut address = 0;
            llvm_error(LLVMOrcLLJITLookup(self.0, &mut address, name.as_ptr()))?;
            Ok(address)
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe {
            let failure = LLVMOrcDisposeLLJIT(self.0);
            if !failure.is_null() {
                LLVMDisposeErrorMessage(LLVMGetErrorMessage(failure));
            }
        }
    }
}

struct Compiler {
    engine: Engine,
    cache: Cache,
    work: WorkDir,
    program: Lowered,
    // None means the direct body is loaded, but its boxed entry is not.
    compiled: BTreeMap<String, Option<u64>>,
}

// All access is under ResolverState's mutex. LLJIT retains code until all tasks join.
unsafe impl Send for Compiler {}

impl Compiler {
    fn bootstrap(&self, flags: &[String]) -> Result<()> {
        let (ir, _) = self.cache.runtime(flags, &self.work.path)?;
        self.engine.add_ir(&ir)?;
        self.add_module(None)
    }

    fn add_module(&self, unit: Option<(&Function, Part)>) -> Result<()> {
        let context = Context::new();
        self.engine.add(
            self.cache
                .jit_module(&context, &self.program, unit, &self.work.path)?,
        )
    }

    fn function(&self, name: &str) -> Result<&Function> {
        self.program
            .functions
            .get(name)
            .ok_or_else(|| error(format!("unknown compiled function {name}")))
    }

    fn materialize(&mut self, name: &str) -> Result<u64> {
        let part = match self.compiled.get(name) {
            Some(Some(address)) => return Ok(*address),
            Some(None) => Part::Wrapper,
            None => Part::Full,
        };
        let function = self.function(name)?;
        self.add_module(Some((function, part)))?;
        let address = self.engine.lookup(&function.symbol)?;
        self.compiled.insert(name.into(), Some(address));
        Ok(address)
    }

    fn variant(&mut self, name: &str, suffix: &str) -> Result<u64> {
        let function = self.function(name)?;
        let symbol = format!("{}_{suffix}", function.symbol);
        if self.compiled.contains_key(name) {
            return self.engine.lookup(&symbol);
        }
        if suffix != "d" || function.resumable() {
            self.materialize(name)?;
            return self.engine.lookup(&symbol);
        }
        self.add_module(Some((function, Part::Direct)))?;
        let address = self.engine.lookup(&symbol)?;
        self.compiled.insert(name.into(), None);
        Ok(address)
    }
}

struct ResolverState {
    compiler: Mutex<Compiler>,
    fail: Fail,
}

unsafe extern "C" fn resolve(
    context: *mut c_void,
    name: *const c_char,
    user: *mut c_void,
) -> Option<PearFunction> {
    // No panic or Rust reference may escape across the C callback boundary.
    let state = unsafe { &*(user.cast::<ResolverState>()) };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let name = unsafe { CStr::from_ptr(name) }
            .to_str()
            .map_err(|_| error("invalid UTF-8 function name"))?;
        let mut compiler = state
            .compiler
            .lock()
            .map_err(|_| error("JIT resolver lock is poisoned"))?;
        if let Some(name) = name.strip_prefix("$direct:") {
            return compiler.variant(name, "d").map(Some);
        }
        if let Some(name) = name.strip_prefix("$async:") {
            return compiler.variant(name, "async").map(Some);
        }
        static BUILTINS: OnceLock<std::collections::BTreeSet<String>> = OnceLock::new();
        if !compiler.program.functions.contains_key(name)
            && BUILTINS
                .get_or_init(|| pear_runtime::signatures().into_keys().collect())
                .contains(name)
        {
            return Ok(None);
        }
        compiler.materialize(name).map(Some)
    }));
    match result {
        Ok(Ok(Some(address))) => {
            Some(unsafe { std::mem::transmute::<usize, PearFunction>(address as usize) })
        }
        Ok(Ok(None)) => None,
        failure => {
            let text = match failure {
                Ok(Err(diagnostics)) => diagnostics
                    .iter()
                    .map(|d| d.message.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => "JIT resolver failed".into(),
            };
            let message = CString::new(text.replace('\0', "\\0")).expect("NUL replaced");
            unsafe {
                (state.fail)(context, message.as_ptr());
            }
            None
        }
    }
}

pub(crate) fn run(
    result: &CheckResult,
    arguments: &[String],
    options: &BuildOptions,
    live_stdout: bool,
) -> Result<RunResult> {
    static RUN_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let _execution_lock = RUN_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .map_err(|_| error("JIT output lock is poisoned"))?;
    let startup = Instant::now();
    let arguments = arguments
        .iter()
        .map(|arg| {
            CString::new(arg.as_str()).map_err(|_| error("program arguments cannot contain NUL"))
        })
        .collect::<Result<Vec<_>>>()?;
    let argv = arguments.iter().map(|arg| arg.as_ptr()).collect::<Vec<_>>();
    let tools = toolchain::discover_toolchain(false)?;
    let mut program = lower::lower(&result.program, true)?;
    let families = program.prune();
    let scheduler = program
        .uses_scheduler()
        .then(|| toolchain::scheduler(true))
        .transpose()?;
    let work = WorkDir::new(options)?;
    let directory = work.path.clone();
    let desktop = result.program.modules.contains_key("std.desktop");
    let ui = result.program.modules.contains_key("std.ui");
    let ui_host = ui.then(|| toolchain::ui_host(true)).transpose()?;
    let options = BuildOptions {
        target: Target::Jit,
        ..options.clone()
    };
    let cache = Cache::new(&tools, &options, desktop)?
        .with_ui_host(ui_host.as_deref())?
        .with_scheduler(scheduler.as_deref())?;
    if let Some(host) = ui_host {
        let path = toolchain::path_cstring(&host)?;
        if unsafe { LLVMLoadLibraryPermanently(path.as_ptr()) } != 0 {
            return Err(error(format!("cannot load std.ui host {}", host.display())));
        }
        let address = unsafe { LLVMSearchForAddressOfSymbol(c"pear_ui_abi".as_ptr()) };
        if address.is_null() {
            return Err(error("std.ui host does not export pear_ui_abi"));
        }
        let abi: unsafe extern "C" fn() -> u32 = unsafe { std::mem::transmute(address) };
        if unsafe { abi() } != 1 {
            return Err(error("incompatible std.ui host ABI (expected 1)"));
        }
    }
    // ORC keeps dynamic libraries loaded. Register the native classes only
    // once per process, even when an embedding runs multiple Pear programs.
    static DESKTOP_LOADED: OnceLock<()> = OnceLock::new();
    if desktop && DESKTOP_LOADED.get().is_none() {
        let library = directory
            .join("desktop")
            .with_extension(std::env::consts::DLL_EXTENSION);
        let mut command = toolchain::clang(&tools, &options);
        command.arg(if cfg!(target_os = "macos") {
            "-dynamiclib"
        } else {
            "-shared"
        });
        toolchain::desktop(&mut command)?;
        crate::execute(command.arg("-o").arg(&library))?;
        let path = toolchain::path_cstring(&library)?;
        if unsafe { LLVMLoadLibraryPermanently(path.as_ptr()) } != 0 {
            return Err(error("cannot load the native desktop library"));
        }
        DESKTOP_LOADED.get_or_init(|| ());
    }
    let engine = Engine::new(&tools, scheduler.as_deref())?;
    let recording = options
        .record_path
        .as_deref()
        .map(toolchain::path_cstring)
        .transpose()?;
    let mut compiler = Compiler {
        engine,
        cache,
        work,
        program,
        compiled: BTreeMap::new(),
    };
    let flags = runtime_flags(desktop, ui, compiler.program.uses_scheduler(), &families);
    compiler.bootstrap(&flags)?;
    let bootstrap: Bootstrap =
        unsafe { std::mem::transmute(compiler.engine.lookup("pear_bootstrap")? as usize) };
    let finish: Finish =
        unsafe { std::mem::transmute(compiler.engine.lookup("pear_finish")? as usize) };
    let fail: Fail = unsafe { std::mem::transmute(compiler.engine.lookup("pear_fail")? as usize) };
    let entry: PearFunction =
        unsafe { std::mem::transmute(compiler.materialize("__pear_entry")? as usize) };
    let state = Box::new(ResolverState {
        compiler: Mutex::new(compiler),
        fail,
    });
    let output_path = toolchain::path_cstring(&directory.join("stdout"))?;
    let error_path = toolchain::path_cstring(&directory.join("stderr"))?;
    let context = unsafe {
        bootstrap(
            resolve,
            (&*state as *const ResolverState).cast_mut().cast(),
            if live_stdout {
                ptr::null()
            } else {
                output_path.as_ptr()
            },
            error_path.as_ptr(),
            recording.as_ref().map_or(ptr::null(), |path| path.as_ptr()),
            argv.len(),
            argv.as_ptr(),
        )
    };
    if context.is_null() {
        return Err(error("cannot allocate runtime context"));
    }
    let startup_seconds = startup.elapsed().as_secs_f64();
    let execution = Instant::now();
    let output = unsafe { entry(context, 0, ptr::null()) };
    let mut failed = 0;
    let exit_code = unsafe { finish(context, output, &mut failed) };
    let execution_seconds = execution.elapsed().as_secs_f64();
    let stdout = if live_stdout {
        String::new()
    } else {
        io(fs::read_to_string(directory.join("stdout")))?
    };
    let stderr = io(fs::read_to_string(directory.join("stderr")))?;
    let compiled_functions = state
        .compiler
        .lock()
        .map_err(|_| error("JIT resolver lock is poisoned"))?
        .compiled
        .keys()
        .cloned()
        .collect();
    Ok(RunResult {
        exit_code,
        runtime_failed: failed != 0,
        stdout,
        stderr,
        startup_seconds,
        execution_seconds,
        compiled_functions,
    })
}
